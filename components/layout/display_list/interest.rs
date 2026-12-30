/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! A display list that holds only what is near the visible area of the page (issue #2357).
//!
//! Only boxes that scroll with the page itself can be left out: nothing under a transform or a
//! sticky or fixed box. Boxes inside a scroll frame or a filtered box are not judged one by one;
//! the frame or the filtered box is left out only as a whole. What a box and all that is painted
//! with it can reach is measured while the list is built and never kept, so it can not go stale.
//! Where that is not known, the box is listed.

use std::sync::Arc;

use app_units::Au;
use rustc_hash::{FxHashMap, FxHashSet};
use servo_base::id::ScrollTreeNodeId;
use style::Zero;
use style::computed_values::text_decoration_thickness::T as TextDecorationThickness;
use style::properties::ComputedValues;
use style::values::computed::{Filter, Image};

use crate::context::ImageResolver;
use crate::display_list::conversions::ToWebRender;
use crate::display_list::moving::MovingBoxes;
use crate::display_list::paint_traversal::TraversalState;
use crate::display_list::resolve_border_image_outset;
use crate::display_list::stacking_context::{
    StackingContext, StackingContextFragments, resolve_underline_offset,
};
use crate::fragment_tree::{BoxFragment, Fragment, FragmentFlags};
use crate::geom::{PhysicalPoint, PhysicalRect};

/// How many viewports before and after the visible one are listed.
const VIEWPORTS_AROUND: i32 = 4;

/// The area that is listed when the page shows `viewport`, both in the coordinates of the
/// document. `None` if it holds all that can be scrolled to, so that nothing is to be left out.
pub(crate) fn area_around(
    viewport: PhysicalRect<Au>,
    content: PhysicalRect<Au>,
) -> Option<PhysicalRect<Au>> {
    let area = viewport.inflate(
        viewport.size.width * VIEWPORTS_AROUND,
        viewport.size.height * VIEWPORTS_AROUND,
    );
    (!area.contains_rect(&content)).then_some(area)
}

/// What is left out of one display list.
pub(crate) struct LeftOut<'a> {
    /// The area that is listed, in the coordinates of the document.
    area: PhysicalRect<Au>,
    /// The scroll node of the page itself.
    root_scroll_node: ScrollTreeNodeId,
    image_resolver: Arc<ImageResolver>,
    moving: &'a MovingBoxes,
    /// What each box can paint in, relative to the content box of its parent. `None` for one
    /// that has to be listed.
    bounds: FxHashMap<*const BoxFragment, Option<PhysicalRect<Au>>>,
    /// The boxes that were left out.
    boxes: FxHashSet<*const BoxFragment>,
    /// How many of the open stacking contexts have a `filter`, which can show a box far from
    /// its place.
    pub(crate) open_filters: u32,
}

impl<'a> LeftOut<'a> {
    pub(crate) fn new(
        area: PhysicalRect<Au>,
        root_scroll_node: ScrollTreeNodeId,
        image_resolver: Arc<ImageResolver>,
        moving: &'a MovingBoxes,
    ) -> Self {
        Self {
            area,
            root_scroll_node,
            image_resolver,
            moving,
            bounds: Default::default(),
            boxes: Default::default(),
            open_filters: 0,
        }
    }

    pub(crate) fn count(&self) -> u32 {
        self.boxes.len() as u32
    }

    /// Whether `fragment`, met with `state`, is left out with all that is painted with it.
    pub(crate) fn leaves_out(&mut self, state: &TraversalState, fragment: &Fragment) -> bool {
        // Only boxes are worth it, and only they are counted.
        let (Fragment::Box(box_fragment) | Fragment::Float(box_fragment)) = fragment else {
            return false;
        };
        // A box with a stacking context is met here too, but its stacking context paints it,
        // and judges it with the scroll node that is its own.
        if box_fragment.stacking_context_type().is_some() {
            return false;
        }
        self.leaves_out_box(state.spatial_id, state.origin, box_fragment)
    }

    pub(crate) fn leaves_out_stacking_context(
        &mut self,
        stacking_context: &StackingContext,
    ) -> bool {
        // With stacking contexts inside it, each of those is judged for itself, but the box
        // of this one has to be visited for them.
        let StackingContextFragments::Fragment(box_fragment) = &stacking_context.fragment else {
            return false;
        };
        if !stacking_context.children.is_empty() ||
            !stacking_context.foreign_objects.is_empty() ||
            stacking_context.reference_frame_info.is_some() ||
            box_fragment.is_root_element() ||
            box_fragment.is_body_element_of_html_element_root()
        {
            return false;
        }
        self.leaves_out_box(
            stacking_context.scroll_tree_node_id,
            stacking_context.containing_block_origin,
            box_fragment,
        )
    }

    fn leaves_out_box(
        &mut self,
        spatial_id: ScrollTreeNodeId,
        origin: PhysicalPoint<Au>,
        box_fragment: &Arc<BoxFragment>,
    ) -> bool {
        if spatial_id != self.root_scroll_node || self.open_filters != 0 {
            return false;
        }
        let Some(bounds) = self.bounds_of_box(box_fragment) else {
            return false;
        };
        if bounds.translate(origin.to_vector()).intersects(&self.area) {
            return false;
        }
        self.boxes.insert(Arc::as_ptr(box_fragment));
        true
    }

    /// What `box_fragment` and all that is painted with it can paint in, relative to the
    /// content box of its parent, or `None` if it has to be listed.
    fn bounds_of_box(&mut self, box_fragment: &Arc<BoxFragment>) -> Option<PhysicalRect<Au>> {
        let key = Arc::as_ptr(box_fragment);
        if let Some(bounds) = self.bounds.get(&key) {
            return *bounds;
        }
        let bounds = self.measure_box(box_fragment);
        self.bounds.insert(key, bounds);
        bounds
    }

    fn measure_box(&mut self, box_fragment: &Arc<BoxFragment>) -> Option<PhysicalRect<Au>> {
        // The box of a `<foreignObject>` is painted by its `<svg>`, and a bound value goes to
        // the list that `Paint` has, which has to hold the box.
        if box_fragment
            .base
            .flags
            .contains(FragmentFlags::IS_SVG_FOREIGN_OBJECT) ||
            self.moving.wants_binding(box_fragment)
        {
            return None;
        }

        let ink = {
            let style = box_fragment.style();
            if self.waits_for_an_image(box_fragment, &style) {
                return None;
            }
            ink_outset(box_fragment, &style)
        };

        let mut bounds = box_fragment.border_rect();
        let content_origin = box_fragment.content_rect().origin.to_vector();
        for child in &box_fragment.children {
            if let Some(child_bounds) = self.bounds_of_child(child)? {
                bounds = bounds.union(&child_bounds.translate(content_origin));
            }
        }
        Some(bounds.inflate(ink, ink))
    }

    /// The bounds of a child relative to the content box of its parent. The inner `None` is for
    /// one that is not painted with the parent.
    fn bounds_of_child(&mut self, child: &Fragment) -> Option<Option<PhysicalRect<Au>>> {
        match child {
            Fragment::Box(box_fragment) | Fragment::Float(box_fragment) => {
                // It is painted by a stacking context, which judges it for itself.
                if box_fragment.stacking_context_type().is_some() &&
                    !box_fragment
                        .base
                        .flags
                        .contains(FragmentFlags::IS_SVG_FOREIGN_OBJECT)
                {
                    return Some(None);
                }
                self.bounds_of_box(box_fragment).map(Some)
            },
            Fragment::LayoutRoot(layout_root) => self.bounds_of_child(&layout_root.inner()),
            Fragment::Positioning(positioning) => {
                let rect = positioning.base.rect();
                let mut bounds = rect;
                for child in &positioning.children {
                    if let Some(child_bounds) = self.bounds_of_child(child)? {
                        bounds = bounds.union(&child_bounds.translate(rect.origin.to_vector()));
                    }
                }
                Some(Some(bounds))
            },
            // The room around glyphs is part of what the box around them is inflated by.
            Fragment::Text(text) => Some(Some(text.base.rect())),
            Fragment::Image(image) => Some(Some(image.base.rect())),
            // `Paint` places the page in the frame by what the list says.
            Fragment::IFrame(_) => None,
            // Painted by the stacking context that the box is part of.
            Fragment::AbsoluteOrFixedPositionedPlaceholder(_) => Some(None),
        }
    }

    /// Images are asked for while the list is built, so a box that has one which is not there
    /// yet is listed: its `load` event must wait for it.
    fn waits_for_an_image(&self, box_fragment: &BoxFragment, style: &ComputedValues) -> bool {
        let node = box_fragment.base.tag.map(|tag| tag.node);
        style
            .get_background()
            .background_image
            .0
            .iter()
            .chain(style.get_svg().mask_image.0.iter())
            .chain(std::iter::once(&style.get_border().border_image_source))
            .filter(|image| matches!(image, Image::Url(_) | Image::ImageSet(_)))
            .any(|image| self.image_resolver.resolve_image(node, image).is_err())
    }
}

/// How far outside its border box and its children a box can paint, on any side. Generous:
/// what is listed without need costs little, what is missing is seen.
fn ink_outset(box_fragment: &BoxFragment, style: &ComputedValues) -> Au {
    let px = |value: f32| Au::from_f32_px(value.abs());
    let font_size = style.get_font().font_size.computed_size.0.px();
    // Glyphs, their decorations and the caret can leave the line.
    let mut outset = px(font_size * 2.0 + 1.0);

    let outline = style.get_outline();
    if !outline.outline_style.none_or_hidden() {
        outset += px(outline.outline_width.0.to_f32_px()) + px(outline.outline_offset.to_f32_px());
    }

    let mut shadows = Au::zero();
    for shadow in style.get_effects().box_shadow.0.iter() {
        if !shadow.inset {
            let offset = shadow
                .base
                .horizontal
                .px()
                .abs()
                .max(shadow.base.vertical.px().abs());
            shadows =
                shadows.max(px(offset) + px(shadow.base.blur.px() * 2.0) + px(shadow.spread.px()));
        }
    }
    for shadow in style.get_inherited_text().text_shadow.0.iter() {
        let offset = shadow.horizontal.px().abs().max(shadow.vertical.px().abs());
        shadows = shadows.max(px(offset) + px(shadow.blur.px() * 2.0));
    }
    outset += shadows;

    for filter in style.get_effects().filter.0.iter() {
        match filter {
            Filter::Blur(radius) => outset += px(radius.px() * 3.0),
            Filter::DropShadow(shadow) => {
                let offset = shadow.horizontal.px().abs().max(shadow.vertical.px().abs());
                outset += px(offset) + px(shadow.blur.px() * 3.0);
            },
            _ => {},
        }
    }

    let border = box_fragment.border().to_webrender();
    let image_outset = resolve_border_image_outset(style.get_border().border_image_outset, border);
    outset += px(image_outset
        .top
        .max(image_outset.right)
        .max(image_outset.bottom)
        .max(image_outset.left));

    if let Some(offset) = resolve_underline_offset(style).non_auto() {
        outset += Au(offset.0.abs());
    }
    if let TextDecorationThickness::LengthPercentage(thickness) =
        style.slow_clone_text_decoration_thickness()
    {
        outset += px(thickness
            .resolve(style.get_font().font_size.computed_size.0)
            .px());
    }
    outset
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::PhysicalSize;

    fn rect(y: i32, height: i32) -> PhysicalRect<Au> {
        PhysicalRect::new(
            PhysicalPoint::new(Au::zero(), Au::from_px(y)),
            PhysicalSize::new(Au::from_px(800), Au::from_px(height)),
        )
    }

    #[test]
    fn a_short_page_is_listed_whole() {
        assert_eq!(area_around(rect(0, 600), rect(0, 3000)), None);
    }

    #[test]
    fn a_long_page_is_listed_around_the_viewport() {
        let area = area_around(rect(6000, 600), rect(0, 96000)).expect("Cut");
        assert_eq!(area.min_y(), Au::from_px(6000 - 4 * 600));
        assert_eq!(area.max_y(), Au::from_px(6600 + 4 * 600));
    }
}
