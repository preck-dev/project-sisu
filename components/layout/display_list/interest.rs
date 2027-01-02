/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! A display list that holds only what is near the visible area of the page (issue #2357), and of
//! each box with a scroll bar of its own what is near what that box shows (issue #2363).
//!
//! A list is cut only while lists follow each other quickly, so that the cost of a step does not
//! grow with the page. The first list is whole, and so is the one that is built once the page is
//! at rest: a page that is only read shows no background however it is scrolled. A new list is
//! built when the page is scrolled near the edge of the listed area, and a script that jumps has
//! the list of the new place sent before the scroll. What only `Paint` moves far, in the middle of
//! a burst, shows the background until that list.
//!
//! While the person holds the thumb of the page's scroll bar, no list is cut (issue #2938): a
//! drag crosses a long page faster than new lists can follow. A page whose last whole list was
//! very large is cut all the same. One that grew so large since its last whole list is found out
//! while the next is built: that one is given up and a cut list is built after all (issue #2990).
//!
//! While the person scrolls, twice as much is listed. Script that is busy builds no list, and
//! what has piled up by then is worked off before the next one, so the page can be scrolled on
//! for much longer than the script was busy.
//!
//! Only boxes that scroll with the page itself or with a scroll frame can be left out, each judged
//! against the area of the one that moves it: nothing under a transform or a sticky or fixed box.
//! Boxes inside a filtered box are not judged one by one; the filtered box is left out only as a
//! whole. (`overflow: hidden` with nothing
//! to scroll makes no scroll frame, so what is inside such a box scrolls with the page.) What a
//! box and all that is painted with it can reach is measured while the list is built and never
//! kept, so it can not go stale. Where that is not known, the box is listed.

use std::cell::{Cell, Ref, RefCell};
use std::sync::Arc;
use std::time::{Duration, Instant};

use app_units::Au;
use euclid::{Point2D, Size2D};
use paint_api::display_list::{PaintDisplayListInfo, ScrollableNodeInfo, SpatialTreeNodeInfo};
use rustc_hash::{FxHashMap, FxHashSet};
use servo_base::id::ScrollTreeNodeId;
use servo_config::pref;
use style::Zero;
use style::computed_values::text_decoration_thickness::T as TextDecorationThickness;
use style::properties::ComputedValues;
use style::values::computed::{Filter, Image};
use style_traits::CSSPixel;
use webrender_api::ExternalScrollId;
use webrender_api::units::LayoutVector2D;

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

/// The same while the person scrolls the page.
const VIEWPORTS_AROUND_SCROLLED: i32 = 8;

/// How many viewports to list around the visible one. `since_scrolled` is `None` if the
/// drawing side has not scrolled the page.
fn viewports_around(since_scrolled: Option<Duration>) -> i32 {
    if since_scrolled.is_some_and(|since| since < QUICKLY) {
        VIEWPORTS_AROUND_SCROLLED
    } else {
        VIEWPORTS_AROUND
    }
}

/// The area that is listed when the page shows `viewport`, both in the coordinates of the
/// document. `None` if it holds all that can be scrolled to, so that nothing is to be left out.
pub(crate) fn area_around(
    viewport: PhysicalRect<Au>,
    content: PhysicalRect<Au>,
    around: i32,
) -> Option<PhysicalRect<Au>> {
    let area = viewport.inflate(viewport.size.width * around, viewport.size.height * around);
    (!area.contains_rect(&content)).then_some(area)
}

/// Lists that follow each other in less than this are cut.
const QUICKLY: Duration = Duration::from_millis(250);

/// Whether the next list is whole because the thumb of the page's scroll bar is held.
/// `whole_bytes` is the size of the last whole list that was built, `most` the largest size of
/// one that is still built over and over while the thumb is held.
fn whole_for_a_held_bar(preference: &str, held: bool, whole_bytes: usize, most: i64) -> bool {
    held && matches!(preference, "" | "burst") &&
        usize::try_from(most).is_ok_and(|most| whole_bytes <= most)
}

/// How long after a cut list, without another one, the whole page is listed again.
const AT_REST: Duration = Duration::from_millis(500);

/// Whether the next list holds only what is near the visible area. `since_last_list` is `None`
/// for the first one. `gliding` says that a script or a key sent the page on its way somewhere,
/// which can be far.
fn cuts(preference: &str, since_last_list: Option<Duration>, gliding: bool) -> bool {
    match preference {
        "always" => true,
        "" | "burst" => !gliding && since_last_list.is_some_and(|since| since < QUICKLY),
        _ => false,
    }
}

/// What the scroll frame of `scroll` shows at `offset` and all that can be scrolled to in it,
/// both in the coordinates of the boxes in it.
pub(crate) fn view_of_frame(
    scroll: &ScrollableNodeInfo,
    offset: LayoutVector2D,
) -> (PhysicalRect<Au>, PhysicalRect<Au>) {
    let au = |x: f32, y: f32| Point2D::new(Au::from_f32_px(x), Au::from_f32_px(y));
    let rect = |x: f32, y: f32, width: f32, height: f32| {
        PhysicalRect::new(au(x, y), au(width, height).to_vector().to_size())
    };
    let shown = scroll.clip_rect.translate(offset);
    let content = scroll.content_rect;
    (
        rect(shown.min.x, shown.min.y, shown.width(), shown.height()),
        rect(
            content.min.x,
            content.min.y,
            content.width(),
            content.height(),
        ),
    )
}

/// The visible area of the page itself and all that can be scrolled to, both in the coordinates
/// of the document.
fn view_of_page(
    scroll: &ScrollableNodeInfo,
    offset: LayoutVector2D,
    viewport_size: Size2D<f32, CSSPixel>,
) -> (PhysicalRect<Au>, PhysicalRect<Au>) {
    let au = |x: f32, y: f32| Point2D::new(Au::from_f32_px(x), Au::from_f32_px(y));
    let viewport = PhysicalRect::new(
        au(offset.x, offset.y),
        au(viewport_size.width, viewport_size.height)
            .to_vector()
            .to_size(),
    );
    (viewport, view_of_frame(scroll, offset).1)
}

/// What the node `id` shows and holds, if it is a node that scrolls: the page itself or a
/// scroll frame. `to` is where it is about to be, if that is not where it is.
pub(crate) fn view_of_node(
    paint_info: &PaintDisplayListInfo,
    viewport_size: Size2D<f32, CSSPixel>,
    id: ScrollTreeNodeId,
    to: Option<LayoutVector2D>,
) -> Option<(ExternalScrollId, PhysicalRect<Au>, PhysicalRect<Au>)> {
    let SpatialTreeNodeInfo::Scroll(ref scroll) = paint_info.scroll_tree.get_node(id).info else {
        return None;
    };
    let offset = to.unwrap_or(scroll.offset);
    let (viewport, content) = if id == paint_info.root_scroll_node_id {
        view_of_page(scroll, offset, viewport_size)
    } else {
        view_of_frame(scroll, offset)
    };
    Some((scroll.external_id, viewport, content))
}

/// Whether a list cut to `area` still serves a page that shows `viewport`: nothing that is near
/// it, by half of what is listed around a viewport at the least, lies outside.
pub(crate) fn holds(
    area: PhysicalRect<Au>,
    viewport: PhysicalRect<Au>,
    content: PhysicalRect<Au>,
) -> bool {
    let near = viewport.inflate(
        viewport.size.width * (VIEWPORTS_AROUND / 2),
        viewport.size.height * (VIEWPORTS_AROUND / 2),
    );
    near.intersection(&content)
        .is_none_or(|near| area.contains_rect(&near))
}

/// What is known of the last display list that was built.
#[derive(Default)]
pub(crate) struct LastList {
    built: Cell<Option<Instant>>,
    /// When the drawing side last said that it had scrolled the page.
    page_scrolled: Cell<Option<Instant>>,
    /// The same of a box in the page.
    box_scrolled: Cell<Option<Instant>>,
    left_out: Cell<u32>,
    /// Whether the person holds the thumb of the page's scroll bar.
    bar_held: Cell<bool>,
    /// The size of the items of the last whole list.
    whole_bytes: Cell<usize>,
    /// The page and the scroll frames of which something was left out, each with the area that
    /// is listed of it.
    areas: RefCell<Vec<(ExternalScrollId, PhysicalRect<Au>)>>,
}

impl LastList {
    pub(crate) fn cuts_next(&self, gliding: bool) -> bool {
        let preference = pref!(layout_display_list_interest_area);
        if self.whole_for_a_held_bar(&preference) {
            return false;
        }
        let since = self.built.get().map(|built| built.elapsed());
        cuts(&preference, since, gliding)
    }

    fn whole_for_a_held_bar(&self, preference: &str) -> bool {
        whole_for_a_held_bar(
            preference,
            self.bar_held.get(),
            self.whole_bytes.get(),
            pref!(layout_display_list_held_bar_max_bytes),
        )
    }

    /// The size past which the next list is given up, if it is to be whole only because the
    /// thumb is held: without that it would be cut, or the list that is shown is cut. How large
    /// the page is now is only known while the list is built.
    pub(crate) fn most_bytes_of_next(&self, gliding: bool) -> Option<usize> {
        let preference = pref!(layout_display_list_interest_area);
        if gliding || !self.whole_for_a_held_bar(&preference) {
            return None;
        }
        let since = self.built.get().map(|built| built.elapsed());
        if !cuts(&preference, since, gliding) && self.areas.borrow().is_empty() {
            return None;
        }
        usize::try_from(pref!(layout_display_list_held_bar_max_bytes)).ok()
    }

    /// A whole list was given up when it had grown to `bytes`.
    pub(crate) fn gave_up(&self, bytes: usize) {
        self.whole_bytes.set(bytes);
    }

    /// The thumb of the page's scroll bar was taken or let go. Returns whether a whole list
    /// is wanted at once: the thumb is taken, and the last list was cut.
    pub(crate) fn set_bar_held(&self, held: bool) -> bool {
        self.bar_held.set(held);
        !self.areas.borrow().is_empty() &&
            self.whole_for_a_held_bar(&pref!(layout_display_list_interest_area))
    }

    /// The size of the items of the list that was just built and recorded.
    pub(crate) fn record_size(&self, bytes: usize) {
        if self.areas.borrow().is_empty() {
            self.whole_bytes.set(bytes);
        }
    }

    /// The drawing side has scrolled the page itself, or with `page` false a box in it, as it
    /// does when the person scrolls.
    pub(crate) fn scrolled_by_renderer(&self, page: bool) {
        let scrolled = if page {
            &self.page_scrolled
        } else {
            &self.box_scrolled
        };
        scrolled.set(Some(Instant::now()));
    }

    /// How many viewports the next list holds around the visible one, if it is cut: of the
    /// page, and of each scroll frame in it.
    pub(crate) fn viewports_around_next(&self) -> (i32, i32) {
        let around = |scrolled: &Cell<Option<Instant>>| {
            viewports_around(scrolled.get().map(|scrolled| scrolled.elapsed()))
        };
        (around(&self.page_scrolled), around(&self.box_scrolled))
    }

    pub(crate) fn record(&self, left_out: Option<&LeftOut>) {
        let count = left_out.map_or(0, |left_out| left_out.boxes.len() as u32);
        self.built.set(Some(Instant::now()));
        self.left_out.set(count);
        let mut areas = self.areas.borrow_mut();
        areas.clear();
        if let Some(left_out) = left_out {
            areas.extend(
                left_out
                    .cut
                    .iter()
                    .filter_map(|id| left_out.areas.get(id).copied()),
            );
        }
    }

    pub(crate) fn forget(&self) {
        self.built.set(None);
        self.left_out.set(0);
        self.areas.borrow_mut().clear();
    }

    /// How many boxes were left out.
    pub(crate) fn left_out(&self) -> u32 {
        self.left_out.get()
    }

    /// What of the page and of each scroll frame the list holds, for those that it does not hold
    /// whole.
    pub(crate) fn areas(&self) -> Ref<'_, Vec<(ExternalScrollId, PhysicalRect<Au>)>> {
        self.areas.borrow()
    }

    /// How long until the page is at rest and its whole list is due, if the last one was cut.
    pub(crate) fn whole_list_due_in(&self) -> Option<Duration> {
        // With "always" the next list would be cut again.
        // The areas first: this is asked after each reflow, and mostly nothing was left out.
        if self.areas.borrow().is_empty() {
            return None;
        }
        if pref!(layout_display_list_interest_area) == "always" {
            return None;
        }
        Some(AT_REST.saturating_sub(self.built.get()?.elapsed()))
    }
}

/// What is left out of one display list.
pub(crate) struct LeftOut<'a> {
    /// What is listed of the page and of each scroll frame that holds more than that, in the
    /// coordinates of the boxes that it moves. The boxes of any other spatial node are listed.
    /// The key is the index of the node in the scroll tree.
    areas: FxHashMap<usize, (ExternalScrollId, PhysicalRect<Au>)>,
    /// Those of which a box was left out.
    cut: FxHashSet<usize>,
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
    /// `None` if neither the page nor any scroll frame holds more than is listed of it, with
    /// `around` viewports of the page and of each frame around the visible one.
    pub(crate) fn new(
        paint_info: &PaintDisplayListInfo,
        (around_page, around_box): (i32, i32),
        image_resolver: Arc<ImageResolver>,
        moving: &'a MovingBoxes,
    ) -> Option<Self> {
        let areas: FxHashMap<_, _> = (0..paint_info.scroll_tree.nodes.len())
            .filter_map(|index| {
                let id = ScrollTreeNodeId { index };
                let (external_id, viewport, content) =
                    view_of_node(paint_info, paint_info.viewport_details.size, id, None)?;
                let around = if id == paint_info.root_scroll_node_id {
                    around_page
                } else {
                    around_box
                };
                let area = area_around(viewport, content, around)?;
                Some((index, (external_id, area)))
            })
            .collect();
        (!areas.is_empty()).then(|| Self {
            areas,
            cut: Default::default(),
            image_resolver,
            moving,
            bounds: Default::default(),
            boxes: Default::default(),
            open_filters: 0,
        })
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
        if self.open_filters != 0 {
            return false;
        }
        let Some(&(_, area)) = self.areas.get(&spatial_id.index) else {
            return false;
        };
        let Some(bounds) = self.bounds_of_box(box_fragment) else {
            return false;
        };
        if bounds.translate(origin.to_vector()).intersects(&area) {
            return false;
        }
        self.cut.insert(spatial_id.index);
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
        assert_eq!(area_around(rect(0, 600), rect(0, 3000), 4), None);
    }

    #[test]
    fn a_long_page_is_listed_around_the_viewport() {
        let area = area_around(rect(6000, 600), rect(0, 96000), 4).expect("Cut");
        assert_eq!(area.min_y(), Au::from_px(6000 - 4 * 600));
        assert_eq!(area.max_y(), Au::from_px(6600 + 4 * 600));
    }

    #[test]
    fn more_is_listed_while_the_person_scrolls() {
        let ms = |ms| Some(Duration::from_millis(ms));
        assert_eq!(viewports_around(None), 4, "Never scrolled");
        assert_eq!(viewports_around(ms(0)), 8);
        assert_eq!(viewports_around(ms(249)), 8);
        assert_eq!(viewports_around(ms(250)), 4, "Scrolled a while ago");
        let area = area_around(rect(6000, 600), rect(0, 96000), 8).expect("Cut");
        assert_eq!(area.min_y(), Au::from_px(6000 - 8 * 600));
        assert_eq!(area.max_y(), Au::from_px(6600 + 8 * 600));
    }

    #[test]
    fn lists_are_cut_only_while_they_follow_each_other_quickly() {
        let ms = |ms| Some(Duration::from_millis(ms));
        assert!(!cuts("burst", None, false), "The first list is whole");
        assert!(cuts("burst", ms(33), false));
        assert!(cuts("", ms(33), false), "The default");
        assert!(!cuts("burst", ms(250), false));
        assert!(!cuts("burst", ms(33), true), "A gliding page");
        assert!(cuts("always", None, true));
        assert!(!cuts("off", ms(33), false));
    }

    #[test]
    fn no_list_is_cut_while_the_bar_is_held_unless_the_page_is_too_large() {
        assert!(whole_for_a_held_bar("", true, 1000, 1000));
        assert!(whole_for_a_held_bar("burst", true, 0, 1000));
        assert!(!whole_for_a_held_bar("", false, 1000, 1000), "Not held");
        assert!(!whole_for_a_held_bar("", true, 1001, 1000), "Too large");
        assert!(!whole_for_a_held_bar("", true, 0, -1), "Switched off");
        assert!(!whole_for_a_held_bar("always", true, 0, 1000));
    }

    #[test]
    fn taking_the_bar_asks_for_a_whole_list_only_after_a_cut_one() {
        let list = LastList::default();
        assert!(!list.set_bar_held(true), "The last list was whole");
        let pipeline = webrender_api::PipelineId(0, 0);
        list.areas
            .borrow_mut()
            .push((ExternalScrollId(0, pipeline), rect(0, 600)));
        assert!(list.set_bar_held(true));
        assert!(!list.set_bar_held(false));
    }

    #[test]
    fn a_whole_list_for_a_held_bar_has_a_limit_if_a_cut_one_would_do() {
        let most = usize::try_from(pref!(layout_display_list_held_bar_max_bytes)).ok();
        let list = LastList::default();
        list.set_bar_held(true);
        assert_eq!(list.most_bytes_of_next(false), None, "The first of all");
        list.record(None);
        assert_eq!(list.most_bytes_of_next(false), most, "Quickly after it");
        assert_eq!(list.most_bytes_of_next(true), None, "A gliding page");
        list.built.set(None);
        assert_eq!(list.most_bytes_of_next(false), None, "Whole anyway");
        let pipeline = webrender_api::PipelineId(0, 0);
        list.areas
            .borrow_mut()
            .push((ExternalScrollId(0, pipeline), rect(0, 600)));
        assert_eq!(list.most_bytes_of_next(false), most, "A cut list is shown");
        list.gave_up(usize::MAX);
        assert_eq!(list.most_bytes_of_next(false), None, "Too large");
    }

    #[test]
    fn a_new_list_is_needed_near_the_edge_of_the_listed_area() {
        let content = rect(0, 96000);
        let area = area_around(rect(6000, 600), content, 4).expect("Cut");
        // Listed from 3600 to 9000; half of the margin is 1200.
        assert!(holds(area, rect(4800, 600), content));
        assert!(!holds(area, rect(4799, 600), content));
        assert!(holds(area, rect(7200, 600), content));
        assert!(!holds(area, rect(7201, 600), content));
        // Where the page ends there is nothing to miss.
        let area = area_around(rect(0, 600), content, 4).expect("Cut");
        assert!(holds(area, rect(0, 600), content));
    }
}
