/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Defines data structures which are consumed by `Paint`.

use std::cell::Cell;
use std::collections::HashMap;

use bitflags::bitflags;
use embedder_traits::ViewportDetails;
use euclid::SideOffsets2D;
use malloc_size_of_derive::MallocSizeOf;
use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};
use servo_base::Epoch;
use servo_base::cross_process_instant::CrossProcessInstant;
use servo_base::id::{ContainerTimingID, LCPCandidateID, ScrollTreeNodeId};
use servo_base::print_tree::PrintTree;
use servo_geometry::FastLayoutTransform;
use style::values::specified::Overflow;
use webrender_api::units::{
    LayoutPixel, LayoutPoint, LayoutRect, LayoutSize, LayoutTransform, LayoutVector2D,
};
use webrender_api::{
    ColorF, ExternalScrollId, PipelineId, PropertyBindingKey, ReferenceFrameKind, ScrollLocation,
    SpatialId, StickyOffsetBounds, TransformStyle,
};

use crate::scene_work::MOST_SCENE_WORK;

/// The most color stops of one gradient, so that they fit into one row of WebRender's buffer.
/// Layout makes no gradient with more.
pub const MOST_GRADIENT_STOPS: usize = 720;

/// How deep the spatial nodes, the clips and the stacking contexts of a display list may be
/// nested, each counted apart. For spatial nodes and stacking contexts this is the limit for all
/// the pages of a window that are embedded in each other, taken together: painting goes down
/// through them in one recursion.
pub const MOST_NESTED: usize = 512;

/// How many stacking contexts, counted with their filters, and how many spatial nodes are around
/// something.
#[derive(Clone, Copy, Debug, Default, Deserialize, MallocSizeOf, PartialEq, Serialize)]
pub struct Nesting {
    pub stacking_contexts: usize,
    pub spatial_nodes: usize,
    /// How many clips are around an embedded page. They make nothing too deep, but each costs
    /// something for all that is in the page: see [`DisplayListDepth::is_too_large_in`].
    pub clips: usize,
}

impl Nesting {
    /// What is nested like `inner` in something that is nested like `self`.
    pub fn with(self, inner: Self) -> Self {
        Self {
            stacking_contexts: self
                .stacking_contexts
                .saturating_add(inner.stacking_contexts),
            spatial_nodes: self.spatial_nodes.saturating_add(inner.spatial_nodes),
            clips: self.clips.saturating_add(inner.clips),
        }
    }

    pub fn is_too_deep(self) -> bool {
        self.stacking_contexts > MOST_NESTED || self.spatial_nodes > MOST_NESTED
    }
}

/// How deep a display list goes.
#[derive(Clone, Debug, Default, Deserialize, MallocSizeOf, PartialEq, Serialize)]
pub struct DisplayListDepth {
    /// The most stacking contexts and spatial nodes that are in each other.
    pub deepest: Nesting,
    /// The pages that the list embeds, in the order of its items, each with what is around it.
    pub embedded: Vec<(PipelineId, Nesting)>,
    /// How often WebRender goes through the clips around the page:
    /// [`SceneWork::walks`](crate::scene_work::SceneWork::walks).
    pub walks: usize,
    /// The work of building the list by itself:
    /// [`SceneWork::total`](crate::scene_work::SceneWork::total).
    pub work: usize,
}

impl DisplayListDepth {
    /// The work that the clips around the page add to its list, if `around` is around it.
    pub fn work_in(&self, around: Nesting) -> usize {
        around.clips.saturating_mul(self.walks)
    }

    /// Whether that is more than WebRender may have.
    pub fn is_too_large_in(&self, around: Nesting) -> bool {
        self.work_in(around) > MOST_SCENE_WORK
    }

    /// All the work of the list in this place. The pages that it embeds are not in it.
    pub fn whole_work_in(&self, around: Nesting) -> usize {
        self.work.saturating_add(self.work_in(around))
    }
}

/// A scroll type, describing whether what kind of action originated this scroll request.
/// This is a bitflag as it is also used to track what kinds of [`ScrollType`]s scroll
/// nodes are sensitive to.
#[derive(Clone, Copy, Debug, Deserialize, MallocSizeOf, PartialEq, Serialize)]
pub struct ScrollType(u8);

bitflags! {
    impl ScrollType: u8 {
        /// This node can be scrolled by mouse wheel or other non-touch input events, or
        /// such an input event originated this scroll.
        const InputEvents = 1 << 0;
        /// This node can be scrolled by script events or script originated this scroll.
        const Script = 1 << 1;
        /// This node can be scrolled by touch direct manipulation, or a touch event
        /// originated this scroll. Distinct from [`Self::InputEvents`] so that `touch-action`
        /// can restrict touch panning without affecting mouse wheel scrolling.
        const Touch = 1 << 2;
    }
}

/// Convert [Overflow] to [ScrollType].
impl From<Overflow> for ScrollType {
    fn from(overflow: Overflow) -> Self {
        match overflow {
            Overflow::Hidden => ScrollType::Script,
            Overflow::Scroll | Overflow::Auto => {
                ScrollType::Script | ScrollType::InputEvents | ScrollType::Touch
            },
            Overflow::Visible | Overflow::Clip => ScrollType::empty(),
        }
    }
}

/// The [ScrollType] of particular node in the vertical and horizontal axes.
#[derive(Clone, Copy, Debug, Deserialize, MallocSizeOf, PartialEq, Serialize)]
pub struct AxesScrollSensitivity {
    pub x: ScrollType,
    pub y: ScrollType,
}

pub use embedder_traits::{ScriptBlocks, TouchAction};

#[derive(Clone, Debug, Deserialize, MallocSizeOf, Serialize)]
pub enum SpatialTreeNodeInfo {
    ReferenceFrame(ReferenceFrameNodeInfo),
    Scroll(ScrollableNodeInfo),
    Sticky(StickyNodeInfo),
}

#[derive(Clone, Debug, Deserialize, MallocSizeOf, Serialize)]
pub struct StickyNodeInfo {
    pub frame_rect: LayoutRect,
    pub margins: SideOffsets2D<Option<f32>, LayoutPixel>,
    pub vertical_offset_bounds: StickyOffsetBounds,
    pub horizontal_offset_bounds: StickyOffsetBounds,
}

impl StickyNodeInfo {
    /// Calculate the sticky offset for this [`StickyNodeInfo`] given information about
    /// sticky positioning from its ancestors.
    ///
    /// This is originally taken from WebRender `SpatialTree` implementation.
    fn calculate_sticky_offset(
        &self,
        viewport_scroll_offset: &LayoutVector2D,
        viewport_rect: &LayoutRect,
    ) -> LayoutVector2D {
        if self.margins.top.is_none() &&
            self.margins.bottom.is_none() &&
            self.margins.left.is_none() &&
            self.margins.right.is_none()
        {
            return LayoutVector2D::zero();
        }

        // The viewport and margins of the item establishes the maximum amount that it can
        // be offset in order to keep it on screen. Since we care about the relationship
        // between the scrolled content and unscrolled viewport we adjust the viewport's
        // position by the scroll offset in order to work with their relative positions on the
        // page.
        let mut sticky_rect = self.frame_rect.translate(*viewport_scroll_offset);

        let mut sticky_offset = LayoutVector2D::zero();
        if let Some(margin) = self.margins.top {
            let top_viewport_edge = viewport_rect.min.y + margin;
            if sticky_rect.min.y < top_viewport_edge {
                // If the sticky rect is positioned above the top edge of the viewport (plus margin)
                // we move it down so that it is fully inside the viewport.
                sticky_offset.y = top_viewport_edge - sticky_rect.min.y;
            }
        }

        // If we don't have a sticky-top offset (sticky_offset.y == 0) then we check for
        // handling the bottom margin case. Note that the "don't have a sticky-top offset"
        // case includes the case where we *had* a sticky-top offset but we reduced it to
        // zero in the above block.
        if sticky_offset.y <= 0.0 &&
            let Some(margin) = self.margins.bottom
        {
            // If sticky_offset.y is nonzero that means we must have set it
            // in the sticky-top handling code above, so this item must have
            // both top and bottom sticky margins. We adjust the item's rect
            // by the top-sticky offset, and then combine any offset from
            // the bottom-sticky calculation into sticky_offset below.
            sticky_rect.min.y += sticky_offset.y;
            sticky_rect.max.y += sticky_offset.y;

            // Same as the above case, but inverted for bottom-sticky items. Here
            // we adjust items upwards, resulting in a negative sticky_offset.y,
            // or reduce the already-present upward adjustment, resulting in a positive
            // sticky_offset.y.
            let bottom_viewport_edge = viewport_rect.max.y - margin;
            if sticky_rect.max.y > bottom_viewport_edge {
                sticky_offset.y += bottom_viewport_edge - sticky_rect.max.y;
            }
        }

        // Same as above, but for the x-axis.
        if let Some(margin) = self.margins.left {
            let left_viewport_edge = viewport_rect.min.x + margin;
            if sticky_rect.min.x < left_viewport_edge {
                sticky_offset.x = left_viewport_edge - sticky_rect.min.x;
            }
        }

        if sticky_offset.x <= 0.0 &&
            let Some(margin) = self.margins.right
        {
            sticky_rect.min.x += sticky_offset.x;
            sticky_rect.max.x += sticky_offset.x;
            let right_viewport_edge = viewport_rect.max.x - margin;
            if sticky_rect.max.x > right_viewport_edge {
                sticky_offset.x += right_viewport_edge - sticky_rect.max.x;
            }
        }

        // The total "sticky offset" and the extra amount we computed as a result of
        // scrolling, stored in sticky_offset needs to be clamped to the provided bounds.
        let clamp =
            |value: f32, bounds: &StickyOffsetBounds| (value).max(bounds.min).min(bounds.max);
        sticky_offset.y = clamp(sticky_offset.y, &self.vertical_offset_bounds);
        sticky_offset.x = clamp(sticky_offset.x, &self.horizontal_offset_bounds);

        sticky_offset
    }
}

#[derive(Clone, Debug, Deserialize, MallocSizeOf, Serialize)]
pub struct ReferenceFrameNodeInfo {
    pub origin: LayoutPoint,
    /// Origin of this frame relative to the document for bounding box queries.
    pub frame_origin_for_query: LayoutPoint,
    pub transform_style: TransformStyle,
    pub transform: FastLayoutTransform,
    pub kind: ReferenceFrameKind,
    /// The number of the binding of the transform, if the display list binds it, so that a
    /// [`PropertyUpdate`] can change it without a new list.
    pub binding: Option<usize>,
}

/// The most values of one kind that a [`PropertyUpdate`] may name.
pub const MOST_PROPERTY_UPDATES: usize = 1024;

/// New values for a display list that `Paint` already has: what a step of a CSS animation
/// changes. See `docs/design/animated-properties.md`.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct PropertyUpdate {
    /// The new transform of a bound reference frame, by its index in the scroll tree.
    pub transforms: Vec<(usize, LayoutTransform)>,
    /// The new opacity of a bound stacking context, by the number of its binding.
    pub opacities: Vec<(usize, f32)>,
    /// The new scrolling area of a scroll node, by its index in the scroll tree.
    pub scrolling_areas: Vec<(usize, LayoutRect)>,
}

impl PropertyUpdate {
    pub fn is_empty(&self) -> bool {
        self.transforms.is_empty() && self.opacities.is_empty() && self.scrolling_areas.is_empty()
    }

    /// Whether one of the kinds of values names more than [`MOST_PROPERTY_UPDATES`] places.
    pub fn is_too_large(&self) -> bool {
        self.transforms.len() > MOST_PROPERTY_UPDATES ||
            self.opacities.len() > MOST_PROPERTY_UPDATES ||
            self.scrolling_areas.len() > MOST_PROPERTY_UPDATES
    }

    /// Leaves out what `scroll_tree` has no place for, and what is no number. `Paint` does this
    /// before it keeps values: a content process must not make it keep more than its list has.
    pub fn keep_what_has_a_place(&mut self, scroll_tree: &ScrollTree) {
        self.transforms.truncate(MOST_PROPERTY_UPDATES);
        self.opacities.truncate(MOST_PROPERTY_UPDATES);
        self.scrolling_areas.truncate(MOST_PROPERTY_UPDATES);
        self.transforms.retain(|(index, transform)| {
            matches!(
                scroll_tree.nodes.get(*index).map(|node| &node.info),
                Some(SpatialTreeNodeInfo::ReferenceFrame(frame))
                    if frame.binding.is_some_and(|number| number < MOST_PROPERTY_UPDATES)
            ) && transform.to_array().iter().all(|value| value.is_finite())
        });
        self.opacities
            .retain(|(number, opacity)| *number < MOST_PROPERTY_UPDATES && opacity.is_finite());
        for (_, opacity) in &mut self.opacities {
            *opacity = opacity.clamp(0.0, 1.0);
        }
        self.scrolling_areas.retain(|(index, area)| {
            matches!(
                scroll_tree.nodes.get(*index).map(|node| &node.info),
                Some(SpatialTreeNodeInfo::Scroll(_))
            ) && [area.min.x, area.min.y, area.max.x, area.max.y]
                .iter()
                .all(|value| value.is_finite())
        });
    }

    /// Takes in a later update: its values replace those of the same places.
    pub fn merge(&mut self, later: PropertyUpdate) {
        fn merge_values<T>(into: &mut Vec<(usize, T)>, later: Vec<(usize, T)>) {
            for (place, value) in later {
                match into.iter_mut().find(|(old, _)| *old == place) {
                    Some(old) => old.1 = value,
                    None => into.push((place, value)),
                }
            }
        }
        merge_values(&mut self.transforms, later.transforms);
        merge_values(&mut self.opacities, later.opacities);
        merge_values(&mut self.scrolling_areas, later.scrolling_areas);
    }
}

/// The key of a binding that nothing ever sets. Layout binds the colour of a transparent
/// rectangle to it where the rectangle has to stay in the scene: WebRender drops a transparent
/// one, but not one whose colour is bound. The broker's gate allows it on such a rectangle only.
///
/// It is not the key of a page's caret, whose lower half is never 0, and not one of
/// [`property_binding_key`], which have the high bit set. `Paint` counts its own up from 0 and
/// does not get this far.
pub const UNSET_BINDING_KEY: u64 = 0x7fff_ffff << 32;

/// The key of binding number `number` of the display list of `pipeline_id`. Layout and `Paint`
/// both make it, so that no message has to name a binding. The high bit keeps it apart from
/// the keys that `Paint` makes for itself. No bit of the pipeline is left out, so two pipelines
/// never share a key. `None` if the numbers are too high for a binding.
pub fn property_binding_key<T: Copy>(
    pipeline_id: PipelineId,
    number: usize,
) -> Option<PropertyBindingKey<T>> {
    if number >= MOST_PROPERTY_UPDATES || pipeline_id.0 >= 1 << 21 {
        return None;
    }
    let namespace = u64::from(0x8000_0000 | (pipeline_id.0 << 10) | number as u32);
    Some(PropertyBindingKey::new(
        (namespace << 32) | u64::from(pipeline_id.1),
    ))
}

/// Whether `key` is one that [`property_binding_key`] makes for `pipeline_id`.
pub fn is_property_binding_key_of<T: Copy>(
    key: PropertyBindingKey<T>,
    pipeline_id: PipelineId,
) -> bool {
    let key: u64 = key.into();
    let number = (key >> 32) as usize % MOST_PROPERTY_UPDATES;
    property_binding_key::<T>(pipeline_id, number).is_some_and(|own| Into::<u64>::into(own) == key)
}

/// Returns the minimum and maximum allowed scroll offsets for a scroll container,
/// given its scrolling area and scrollport rectangles.
pub fn scroll_range_for_scrolling_area_and_scrollport(
    scrolling_area: &LayoutRect,
    scrollport: &LayoutRect,
) -> (LayoutVector2D, LayoutVector2D) {
    (
        (scrolling_area.min - scrollport.min).min(LayoutVector2D::zero()),
        (scrolling_area.max - scrollport.max).max(LayoutVector2D::zero()),
    )
}

/// How wide the site wants a scroll bar (`scrollbar-width`).
/// <https://drafts.csswg.org/css-scrollbars-1/#scrollbar-width>
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, MallocSizeOf, PartialEq, Serialize)]
pub enum ScrollbarWidth {
    #[default]
    Auto,
    Thin,
    /// No bar. The node scrolls as before.
    None,
}

/// What a site says about the two bars of a scroll node. They differ where
/// `::-webkit-scrollbar` hides only one of them.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, MallocSizeOf, PartialEq, Serialize)]
pub struct ScrollbarWidths {
    /// The upright bar.
    pub vertical: ScrollbarWidth,
    /// The bar that lies.
    pub horizontal: ScrollbarWidth,
}

/// Data stored for nodes in the [ScrollTree] that actually scroll,
/// as opposed to reference frames and sticky nodes which do not.
#[derive(Clone, Debug, Deserialize, MallocSizeOf, Serialize)]
pub struct ScrollableNodeInfo {
    /// The external scroll id of this node, used to track
    /// it between successive re-layouts.
    pub external_id: ExternalScrollId,

    /// The content rectangle for this scroll node. Also called "scrolling area"
    /// or "scrollable overflow rectangle".
    /// <https://www.w3.org/TR/cssom-view-1/#scrolling-area>
    /// <https://www.w3.org/TR/css-overflow-3/#scrollable-overflow-rectangle>
    pub content_rect: LayoutRect,

    /// The clip rectange (scrollport) for this scroll node.
    /// <https://www.w3.org/TR/css-overflow-3/#scrollport>
    pub clip_rect: LayoutRect,

    /// Whether this `ScrollableNode` is sensitive to input events.
    pub scroll_sensitivity: AxesScrollSensitivity,

    /// The effective `touch-action` value for this node. The sensitivity above
    /// is already restricted accordingly (e.g. `pan-x` strips `InputEvents`
    /// from the y axis), so this field is only consulted to decide the axis
    /// lock policy at pan-start.
    pub touch_action: TouchAction,

    /// What the site says about the bars of this node.
    pub scrollbar_widths: ScrollbarWidths,

    /// The current offset of this scroll node.
    pub offset: LayoutVector2D,

    /// Whether or not the scroll offset of this node has changed and it needs it's
    /// cached transformations invalidated.
    pub offset_changed: Cell<bool>,
}

impl ScrollableNodeInfo {
    pub fn scroll_range(&self) -> (LayoutVector2D, LayoutVector2D) {
        scroll_range_for_scrolling_area_and_scrollport(&self.content_rect, &self.clip_rect)
    }

    fn scroll_to_offset(
        &mut self,
        new_offset: LayoutVector2D,
        context: ScrollType,
    ) -> Option<LayoutVector2D> {
        if !self.scroll_sensitivity.x.contains(context) &&
            !self.scroll_sensitivity.y.contains(context)
        {
            return None;
        }

        let original_layer_scroll_offset = self.offset;
        self.offset = self.clamped_offset(self.offset, new_offset, context);

        if self.offset != original_layer_scroll_offset {
            self.offset_changed.set(true);
            Some(self.offset)
        } else {
            None
        }
    }

    /// The offset that a node at `from` has after it was asked to go to `to`.
    fn clamped_offset(
        &self,
        from: LayoutVector2D,
        to: LayoutVector2D,
        context: ScrollType,
    ) -> LayoutVector2D {
        let mut offset = from;
        let (min_scroll_range, max_scroll_range) = self.scroll_range();
        if min_scroll_range.x != max_scroll_range.x && self.scroll_sensitivity.x.contains(context) {
            offset.x = to.x.clamp(min_scroll_range.x, max_scroll_range.x);
        }
        if min_scroll_range.y != max_scroll_range.y && self.scroll_sensitivity.y.contains(context) {
            offset.y = to.y.clamp(min_scroll_range.y, max_scroll_range.y);
        }
        offset
    }

    fn scroll_to_webrender_location(
        &mut self,
        scroll_location: ScrollLocation,
        context: ScrollType,
    ) -> Option<LayoutVector2D> {
        if !self.scroll_sensitivity.x.contains(context) &&
            !self.scroll_sensitivity.y.contains(context)
        {
            return None;
        }

        let (min_scroll_range, max_scroll_range) = self.scroll_range();
        let delta = match scroll_location {
            ScrollLocation::Delta(delta) => delta,
            ScrollLocation::Start => {
                let start = min_scroll_range.y;
                if self.offset.y.round() <= start {
                    // Nothing to do on this layer.
                    return None;
                }

                self.offset.y = start;
                self.offset_changed.set(true);
                return Some(self.offset);
            },
            ScrollLocation::End => {
                let end = max_scroll_range.y;
                if self.offset.y.round() >= end {
                    // Nothing to do on this layer.
                    return None;
                }

                self.offset.y = end;
                self.offset_changed.set(true);
                return Some(self.offset);
            },
        };

        self.scroll_to_offset(self.offset + delta, context)
    }

    pub(crate) fn sensitive_to_user_input(&self) -> bool {
        let user_input = ScrollType::InputEvents | ScrollType::Touch;
        self.scroll_sensitivity.x.intersects(user_input) ||
            self.scroll_sensitivity.y.intersects(user_input)
    }
}

/// A cached of transforms of a particular [`ScrollTree`] node in both directions:
/// mapping from node-relative points to root-relative points and vice-versa.
///
/// Potential ideas for improvement:
///  - Test optimizing simple translations to avoid having to do full matrix
///    multiplication when transforms are not involved.
#[derive(Clone, Copy, Debug, Default, Deserialize, MallocSizeOf, Serialize)]
pub struct ScrollTreeNodeTransformationCache {
    node_to_root_transform: FastLayoutTransform,
    root_to_node_transform: Option<FastLayoutTransform>,
    nearest_scrolling_ancestor_offset: LayoutVector2D,
    nearest_scrolling_ancestor_viewport: LayoutRect,
    cumulative_sticky_offsets: LayoutVector2D,
}

#[derive(Clone, Debug, Deserialize, MallocSizeOf, Serialize)]
/// A node in a tree of scroll nodes. This may either be a scrollable
/// node which responds to scroll events or a non-scrollable one.
pub struct ScrollTreeNode {
    /// The index of the parent of this node in the tree. If this is
    /// None then this is the root node.
    pub parent: Option<ScrollTreeNodeId>,

    /// The children of this [`ScrollTreeNode`].
    pub children: Vec<ScrollTreeNodeId>,

    /// The WebRender id, which is filled in when this tree is serialiezd
    /// into a WebRender display list.
    pub webrender_id: Option<SpatialId>,

    /// Specific information about this node, depending on whether it is a scroll node
    /// or a reference frame.
    pub info: SpatialTreeNodeInfo,

    /// Cached transformation information that's used to do things like hit testing
    /// and viewport bounding box calculation.
    transformation_cache: Cell<Option<ScrollTreeNodeTransformationCache>>,
}

impl ScrollTreeNode {
    /// Get the WebRender [`SpatialId`] for the given [`ScrollNodeId`]. This will
    /// panic if [`ScrollTree::build_display_list`] has not been called yet.
    pub fn webrender_id(&self) -> SpatialId {
        self.webrender_id
            .expect("Should have called ScrollTree::build_display_list before querying SpatialId")
    }

    /// Get the external id of this node.
    pub fn external_id(&self) -> Option<ExternalScrollId> {
        match self.info {
            SpatialTreeNodeInfo::Scroll(ref info) => Some(info.external_id),
            _ => None,
        }
    }

    /// Get the offset id of this node if it applies.
    pub fn offset(&self) -> Option<LayoutVector2D> {
        match self.info {
            SpatialTreeNodeInfo::Scroll(ref info) => Some(info.offset),
            _ => None,
        }
    }

    /// Scroll this node given a WebRender ScrollLocation. Returns a tuple that can
    /// be used to scroll an individual WebRender scroll frame if the operation
    /// actually changed an offset.
    fn scroll(
        &mut self,
        scroll_location: ScrollLocation,
        context: ScrollType,
    ) -> Option<(ExternalScrollId, LayoutVector2D)> {
        let SpatialTreeNodeInfo::Scroll(ref mut info) = self.info else {
            return None;
        };

        info.scroll_to_webrender_location(scroll_location, context)
            .map(|location| (info.external_id, location))
    }

    pub fn debug_print(&self, print_tree: &mut PrintTree, node_index: usize) {
        match &self.info {
            SpatialTreeNodeInfo::ReferenceFrame(info) => {
                print_tree.new_level(format!(
                    "Reference Frame({node_index}): webrender_id={:?}\
                        \norigin: {:?}\
                        \ntransform_style: {:?}\
                        \ntransform: {:?}\
                        \nkind: {:?}",
                    self.webrender_id, info.origin, info.transform_style, info.transform, info.kind,
                ));
            },
            SpatialTreeNodeInfo::Scroll(info) => {
                print_tree.new_level(format!(
                    "Scroll Frame({node_index}): webrender_id={:?}\
                        \nexternal_id: {:?}\
                        \ncontent_rect: {:?}\
                        \nclip_rect: {:?}\
                        \nscroll_sensitivity: {:?}\
                        \noffset: {:?}",
                    self.webrender_id,
                    info.external_id,
                    info.content_rect,
                    info.clip_rect,
                    info.scroll_sensitivity,
                    info.offset,
                ));
            },
            SpatialTreeNodeInfo::Sticky(info) => {
                print_tree.new_level(format!(
                    "Sticky Frame({node_index}): webrender_id={:?}\
                        \nframe_rect: {:?}\
                        \nmargins: {:?}\
                        \nhorizontal_offset_bounds: {:?}\
                        \nvertical_offset_bounds: {:?}",
                    self.webrender_id,
                    info.frame_rect,
                    info.margins,
                    info.horizontal_offset_bounds,
                    info.vertical_offset_bounds,
                ));
            },
        };
    }

    fn invalidate_cached_transforms(&self, scroll_tree: &ScrollTree, ancestors_invalid: bool) {
        let node_invalid = match &self.info {
            SpatialTreeNodeInfo::Scroll(info) => info.offset_changed.take(),
            _ => false,
        };

        let invalid = node_invalid || ancestors_invalid;
        if invalid {
            self.transformation_cache.set(None);
        }

        for child_id in &self.children {
            scroll_tree
                .get_node(*child_id)
                .invalidate_cached_transforms(scroll_tree, invalid);
        }
    }
}

/// A tree of spatial nodes, which mirrors the spatial nodes in the WebRender
/// display list, except these are used for scrolling in `Paint` so that
/// new offsets can be sent to WebRender.
#[derive(Clone, Debug, Default, Deserialize, MallocSizeOf, Serialize)]
pub struct ScrollTree {
    /// A list of `Paint`-side scroll nodes that describe the tree
    /// of WebRender spatial nodes, used by `Paint` to scroll the
    /// contents of the display list.
    pub nodes: Vec<ScrollTreeNode>,
}

impl ScrollTree {
    /// Add a scroll node to this ScrollTree returning the id of the new node.
    pub fn add_scroll_tree_node(
        &mut self,
        parent: Option<ScrollTreeNodeId>,
        info: SpatialTreeNodeInfo,
    ) -> ScrollTreeNodeId {
        self.nodes.push(ScrollTreeNode {
            parent,
            children: Vec::new(),
            webrender_id: None,
            info,
            transformation_cache: Cell::default(),
        });

        let new_node_id = ScrollTreeNodeId {
            index: self.nodes.len() - 1,
        };

        if let Some(parent_id) = parent {
            self.get_node_mut(parent_id).children.push(new_node_id);
        }

        new_node_id
    }

    /// Once WebRender display list construction is complete for this [`ScrollTree`], update
    /// the mapping of nodes to WebRender [`SpatialId`]s.
    pub fn update_mapping(&mut self, mapping: Vec<SpatialId>) {
        for (spatial_id, node) in mapping.into_iter().zip(self.nodes.iter_mut()) {
            node.webrender_id = Some(spatial_id);
        }
    }

    /// Get a mutable reference to the node with the given index.
    pub fn get_node_mut(&mut self, id: ScrollTreeNodeId) -> &mut ScrollTreeNode {
        &mut self.nodes[id.index]
    }

    /// Get an immutable reference to the node with the given index.
    pub fn get_node(&self, id: ScrollTreeNodeId) -> &ScrollTreeNode {
        &self.nodes[id.index]
    }

    /// Get the WebRender [`SpatialId`] for the given [`ScrollNodeId`]. This will
    /// panic if [`ScrollTree::build_display_list`] has not been called yet.
    pub fn webrender_id(&self, id: ScrollTreeNodeId) -> SpatialId {
        self.get_node(id).webrender_id()
    }

    pub fn scroll_node_or_ancestor_inner(
        &mut self,
        scroll_node_id: ScrollTreeNodeId,
        scroll_location: ScrollLocation,
        context: ScrollType,
    ) -> Option<(ExternalScrollId, LayoutVector2D)> {
        let parent = {
            let node = &mut self.get_node_mut(scroll_node_id);
            let result = node.scroll(scroll_location, context);
            if result.is_some() {
                return result;
            }
            node.parent
        };

        parent
            .and_then(|parent| self.scroll_node_or_ancestor_inner(parent, scroll_location, context))
    }

    pub fn node_with_external_scroll_node_id(
        &self,
        external_id: ExternalScrollId,
    ) -> Option<ScrollTreeNodeId> {
        self.nodes
            .iter()
            .enumerate()
            .find_map(|(index, node)| match &node.info {
                SpatialTreeNodeInfo::Scroll(info) if info.external_id == external_id => {
                    Some(ScrollTreeNodeId { index })
                },
                _ => None,
            })
    }

    /// Look up the [`TouchAction`] and the structurally scrollable axes
    /// for the scroll node with the given [`ExternalScrollId`].
    /// Used by the paint side at pan-start to decide the axis-lock policy.
    pub fn touch_action_and_scrollable_axes_for(
        &self,
        external_id: ExternalScrollId,
    ) -> Option<(TouchAction, bool, bool)> {
        let node_id = self.node_with_external_scroll_node_id(external_id)?;
        let SpatialTreeNodeInfo::Scroll(scroll_node_info) = &self.get_node(node_id).info else {
            return None;
        };
        let (min_scroll_range, max_scroll_range) = scroll_node_info.scroll_range();
        Some((
            scroll_node_info.touch_action,
            min_scroll_range.x != max_scroll_range.x,
            min_scroll_range.y != max_scroll_range.y,
        ))
    }

    /// Scroll the scroll node with the given [`ExternalScrollId`] on this scroll tree. If
    /// the node cannot be scrolled, because it's already scrolled to the maximum scroll
    /// extent, try to scroll an ancestor of this node. Returns the node scrolled and the
    /// new offset if a scroll was performed, otherwise returns None.
    pub fn scroll_node_or_ancestor(
        &mut self,
        external_id: ExternalScrollId,
        scroll_location: ScrollLocation,
        context: ScrollType,
    ) -> Option<(ExternalScrollId, LayoutVector2D)> {
        let scroll_node_id = self.node_with_external_scroll_node_id(external_id)?;
        let result = self.scroll_node_or_ancestor_inner(scroll_node_id, scroll_location, context);
        if result.is_some() {
            self.invalidate_cached_transforms();
        }
        result
    }

    /// Which node [`ScrollTree::scroll_node_or_ancestor`] would scroll by `delta`, and to which
    /// offset, if every node that has a `pending` offset were there already. Nothing is moved.
    pub fn scroll_target(
        &self,
        external_id: ExternalScrollId,
        delta: LayoutVector2D,
        context: ScrollType,
        pending: impl Fn(ExternalScrollId) -> Option<LayoutVector2D>,
    ) -> Option<(ExternalScrollId, LayoutVector2D)> {
        let mut next = self.node_with_external_scroll_node_id(external_id);
        while let Some(id) = next {
            let node = self.get_node(id);
            if let SpatialTreeNodeInfo::Scroll(ref info) = node.info {
                // The content may have shrunk since the node set out.
                let from = pending(info.external_id).map_or(info.offset, |pending| {
                    info.clamped_offset(info.offset, pending, context)
                });
                let to = info.clamped_offset(from, from + delta, context);
                if to != from {
                    return Some((info.external_id, to));
                }
            }
            next = node.parent;
        }
        None
    }

    /// Whether the innermost box at or around the node with this id that a person can scroll
    /// the way of `delta` has no room to scroll that way at all.
    pub fn innermost_box_has_no_room(
        &self,
        external_id: ExternalScrollId,
        delta: LayoutVector2D,
    ) -> bool {
        let mut next = self.node_with_external_scroll_node_id(external_id);
        while let Some(id) = next {
            let node = self.get_node(id);
            if let SpatialTreeNodeInfo::Scroll(ref info) = node.info {
                let person = ScrollType::InputEvents;
                let sideways = delta.x != 0.0 && info.scroll_sensitivity.x.contains(person);
                let up_or_down = delta.y != 0.0 && info.scroll_sensitivity.y.contains(person);
                if sideways || up_or_down {
                    let (min, max) = info.scroll_range();
                    return !(sideways && min.x != max.x) && !(up_or_down && min.y != max.y);
                }
            }
            next = node.parent;
        }
        false
    }

    /// The offset of the node with this id, and the offset that it would have after it was
    /// asked to go to `to`. Nothing is moved.
    pub fn reachable_offset(
        &self,
        external_id: ExternalScrollId,
        to: LayoutVector2D,
        context: ScrollType,
    ) -> Option<(LayoutVector2D, LayoutVector2D)> {
        self.nodes.iter().find_map(|node| match node.info {
            SpatialTreeNodeInfo::Scroll(ref info) if info.external_id == external_id => {
                Some((info.offset, info.clamped_offset(info.offset, to, context)))
            },
            _ => None,
        })
    }

    /// The first node, from this one up, that a person can scroll, and whether sideways and
    /// whether up and down. `None` if nothing there can move.
    pub fn scrollable_node_or_ancestor(
        &self,
        external_id: ExternalScrollId,
    ) -> Option<(ExternalScrollId, bool, bool)> {
        let mut next = self.node_with_external_scroll_node_id(external_id);
        while let Some(id) = next {
            let node = self.get_node(id);
            if let SpatialTreeNodeInfo::Scroll(ref info) = node.info {
                let (min, max) = info.scroll_range();
                let person = ScrollType::InputEvents;
                let sideways = min.x != max.x && info.scroll_sensitivity.x.contains(person);
                let up_and_down = min.y != max.y && info.scroll_sensitivity.y.contains(person);
                if sideways || up_and_down {
                    return Some((info.external_id, sideways, up_and_down));
                }
            }
            next = node.parent;
        }
        None
    }

    /// Given an [`ExternalScrollId`] and an offset, update the scroll offset of the scroll node
    /// with the given id.
    pub fn set_scroll_offset_for_node_with_external_scroll_id(
        &mut self,
        external_scroll_id: ExternalScrollId,
        offset: LayoutVector2D,
        context: ScrollType,
    ) -> Option<LayoutVector2D> {
        let result = self.nodes.iter_mut().find_map(|node| match node.info {
            SpatialTreeNodeInfo::Scroll(ref mut scroll_info)
                if scroll_info.external_id == external_scroll_id =>
            {
                scroll_info.scroll_to_offset(offset, context)
            },
            _ => None,
        });

        if result.is_some() {
            self.invalidate_cached_transforms();
        }

        result
    }

    /// Given a set of all scroll offsets coming from the Servo renderer, update all of the offsets
    /// for nodes that actually exist in this tree.
    ///
    /// Returns a map of all scroll offsets which were actually set.
    pub fn set_all_scroll_offsets(
        &mut self,
        offsets: &FxHashMap<ExternalScrollId, LayoutVector2D>,
    ) -> FxHashMap<ExternalScrollId, LayoutVector2D> {
        let mut result = FxHashMap::default();
        for node in self.nodes.iter_mut() {
            if let SpatialTreeNodeInfo::Scroll(ref mut scroll_info) = node.info &&
                let Some(offset) = offsets.get(&scroll_info.external_id) &&
                let Some(result_offset) =
                    scroll_info.scroll_to_offset(*offset, ScrollType::Script)
            {
                result.insert(scroll_info.external_id, result_offset);
            }
        }

        if !result.is_empty() {
            self.invalidate_cached_transforms();
        }

        result
    }

    /// Set the offsets of all scrolling nodes in this tree to 0.
    pub fn reset_all_scroll_offsets(&mut self) {
        for node in self.nodes.iter_mut() {
            if let SpatialTreeNodeInfo::Scroll(ref mut scroll_info) = node.info {
                scroll_info.scroll_to_offset(LayoutVector2D::zero(), ScrollType::Script);
            }
        }

        self.invalidate_cached_transforms();
    }

    /// Collect all of the scroll offsets of the scrolling nodes of this tree into a
    /// [`HashMap`] which can be applied to another tree.
    pub fn scroll_offsets(&self) -> FxHashMap<ExternalScrollId, LayoutVector2D> {
        HashMap::from_iter(self.nodes.iter().filter_map(|node| match node.info {
            SpatialTreeNodeInfo::Scroll(ref scroll_info) => {
                Some((scroll_info.external_id, scroll_info.offset))
            },
            _ => None,
        }))
    }

    /// Get the scroll offset for the given [`ExternalScrollId`] or `None` if that node cannot
    /// be found in the tree.
    pub fn scroll_offset(&self, id: ExternalScrollId) -> Option<LayoutVector2D> {
        self.nodes.iter().find_map(|node| match node.info {
            SpatialTreeNodeInfo::Scroll(ref info) if info.external_id == id => Some(info.offset),
            _ => None,
        })
    }

    /// Find a transformation that can convert a point in the node coordinate system to a
    /// point in the root coordinate system.
    pub fn cumulative_node_to_root_transform(
        &self,
        node_id: ScrollTreeNodeId,
    ) -> FastLayoutTransform {
        self.cumulative_node_transform(node_id)
            .node_to_root_transform
    }

    /// Find a transformation that can convert a point in the root coordinate system to a
    /// point in the coordinate system of the given node. This may be `None` if the cumulative
    /// transform is uninvertible.
    pub fn cumulative_root_to_node_transform(
        &self,
        node_id: ScrollTreeNodeId,
    ) -> Option<FastLayoutTransform> {
        self.cumulative_node_transform(node_id)
            .root_to_node_transform
    }

    /// Find the untransformed offset in the initial containing block of the nearest
    /// inclusive ancestor reference frame for the given spatial tree node.
    pub fn reference_frame_offset(&self, node_id: ScrollTreeNodeId) -> LayoutPoint {
        let mut maybe_node_id = Some(node_id);
        while let Some(node_id) = maybe_node_id {
            let node = self.get_node(node_id);
            if let SpatialTreeNodeInfo::ReferenceFrame(reference_frame) = &node.info {
                return reference_frame.frame_origin_for_query;
            }
            maybe_node_id = node.parent;
        }
        Default::default()
    }

    /// Find the cumulative offsets of sticky positioned boxes from the given node up to
    /// the root.
    pub fn cumulative_sticky_offsets(&self, node_id: ScrollTreeNodeId) -> LayoutVector2D {
        self.cumulative_node_transform(node_id)
            .cumulative_sticky_offsets
    }

    #[servo_tracing::instrument(name = "ScrollTree::cumulative_node_transform", skip_all)]
    fn cumulative_node_transform(
        &self,
        node_id: ScrollTreeNodeId,
    ) -> ScrollTreeNodeTransformationCache {
        let node = self.get_node(node_id);
        if let Some(cached_transforms) = node.transformation_cache.get() {
            return cached_transforms;
        }

        let transforms = self.cumulative_node_transform_inner(node);
        node.transformation_cache.set(Some(transforms));
        transforms
    }

    /// This is a replication of WebRender's code for determining the transform to use for
    /// a reference frame which takes into account perspective frames that scroll relative
    /// to different scroll frames.
    fn reference_frame_transform(
        &self,
        node: &ScrollTreeNode,
        info: &ReferenceFrameNodeInfo,
        cumulative_sticky_offset: LayoutVector2D,
    ) -> FastLayoutTransform {
        let ReferenceFrameKind::Perspective {
            scrolling_relative_to: Some(scrolling_relative_to),
        } = &info.kind
        else {
            return info.transform;
        };

        let mut scroll_offset = LayoutVector2D::zero();
        let mut current_node = node;
        let mut ending_cumulative_sticky_offset = LayoutVector2D::zero();

        while let Some(parent_id) = current_node.parent {
            let parent_node = self.get_node(parent_id);
            if let SpatialTreeNodeInfo::Scroll(parent_info) = &parent_node.info {
                if parent_info.external_id == *scrolling_relative_to {
                    ending_cumulative_sticky_offset = self.cumulative_sticky_offsets(parent_id);
                    break;
                }
                scroll_offset += parent_info.offset;
            }
            current_node = parent_node;
        }

        scroll_offset -= cumulative_sticky_offset - ending_cumulative_sticky_offset;
        info.transform
            .pre_translate(-scroll_offset)
            .then_translate(scroll_offset)
    }

    /// Traverse a scroll node to its root to calculate the transform.
    #[servo_tracing::instrument(name = "ScrollTree::cumulative_node_transform_inner", skip_all)]
    fn cumulative_node_transform_inner(
        &self,
        node: &ScrollTreeNode,
    ) -> ScrollTreeNodeTransformationCache {
        let parent_transforms = node
            .parent
            .map(|parent_id| self.cumulative_node_transform(parent_id))
            .unwrap_or_default();

        let node_to_root_transform = |node_to_parent_transform: FastLayoutTransform| {
            node_to_parent_transform.then(&parent_transforms.node_to_root_transform)
        };
        let root_to_node_transform = |parent_to_node_transform: FastLayoutTransform| {
            parent_transforms
                .root_to_node_transform
                .map_or(parent_to_node_transform, |parent_transform| {
                    parent_transform.then(&parent_to_node_transform)
                })
        };

        match &node.info {
            SpatialTreeNodeInfo::ReferenceFrame(info) => {
                // To apply a transformation we need to make sure the rectangle's
                // coordinate space is the same as reference frame's coordinate space.
                let offset = info.frame_origin_for_query.to_vector();
                let transform = self.reference_frame_transform(
                    node,
                    info,
                    parent_transforms.cumulative_sticky_offsets,
                );
                let node_to_parent_transform =
                    transform.pre_translate(-offset).then_translate(offset);
                let parent_to_node_transform = transform.inverse().map(|inverse_transform| {
                    FastLayoutTransform::Offset(-info.origin.to_vector()).then(&inverse_transform)
                });
                ScrollTreeNodeTransformationCache {
                    node_to_root_transform: node_to_root_transform(node_to_parent_transform),
                    root_to_node_transform: parent_to_node_transform.map(root_to_node_transform),
                    nearest_scrolling_ancestor_viewport: parent_transforms
                        .nearest_scrolling_ancestor_viewport
                        .translate(-info.origin.to_vector()),
                    nearest_scrolling_ancestor_offset: parent_transforms
                        .nearest_scrolling_ancestor_offset,
                    cumulative_sticky_offsets: parent_transforms.cumulative_sticky_offsets,
                }
            },
            SpatialTreeNodeInfo::Scroll(info) => {
                let node_to_parent_transform = FastLayoutTransform::Offset(-info.offset);
                let parent_to_node_transform = node_to_parent_transform.inverse();
                ScrollTreeNodeTransformationCache {
                    node_to_root_transform: node_to_root_transform(node_to_parent_transform),
                    root_to_node_transform: parent_to_node_transform.map(root_to_node_transform),
                    nearest_scrolling_ancestor_viewport: info.clip_rect,
                    nearest_scrolling_ancestor_offset: -info.offset,
                    cumulative_sticky_offsets: parent_transforms.cumulative_sticky_offsets,
                }
            },

            SpatialTreeNodeInfo::Sticky(info) => {
                let offset = info.calculate_sticky_offset(
                    &parent_transforms.nearest_scrolling_ancestor_offset,
                    &parent_transforms.nearest_scrolling_ancestor_viewport,
                );
                let node_to_parent_transform = FastLayoutTransform::Offset(offset);
                let parent_to_node_transform = node_to_parent_transform.inverse();
                ScrollTreeNodeTransformationCache {
                    node_to_root_transform: node_to_root_transform(node_to_parent_transform),
                    root_to_node_transform: parent_to_node_transform.map(root_to_node_transform),
                    nearest_scrolling_ancestor_viewport: parent_transforms
                        .nearest_scrolling_ancestor_viewport,
                    nearest_scrolling_ancestor_offset: parent_transforms
                        .nearest_scrolling_ancestor_offset +
                        offset,
                    cumulative_sticky_offsets: parent_transforms.cumulative_sticky_offsets + offset,
                }
            },
        }
    }

    /// Writes the values of `update` that belong to the spatial tree: the transforms of bound
    /// reference frames and the scrolling areas. A node that is scrolled further than its new
    /// area goes is moved back; those are returned with their new offsets.
    pub fn apply_property_update(
        &mut self,
        update: &PropertyUpdate,
    ) -> Vec<(ExternalScrollId, LayoutVector2D)> {
        for (index, transform) in &update.transforms {
            if let Some(SpatialTreeNodeInfo::ReferenceFrame(frame)) =
                self.nodes.get_mut(*index).map(|node| &mut node.info) &&
                frame.binding.is_some()
            {
                frame.transform = (*transform).into();
            }
        }
        let mut moved_back = Vec::new();
        for (index, area) in &update.scrolling_areas {
            if let Some(SpatialTreeNodeInfo::Scroll(scroll)) =
                self.nodes.get_mut(*index).map(|node| &mut node.info)
            {
                scroll.content_rect = *area;
                let (least, most) = scroll.scroll_range();
                let offset = LayoutVector2D::new(
                    scroll.offset.x.max(least.x).min(most.x),
                    scroll.offset.y.max(least.y).min(most.y),
                );
                if offset != scroll.offset {
                    scroll.offset = offset;
                    moved_back.push((scroll.external_id, offset));
                }
            }
        }
        // Every node below a changed one has a cached transform of the old value.
        for node in &self.nodes {
            node.transformation_cache.set(None);
        }
        moved_back
    }

    #[servo_tracing::instrument(name = "ScrollTree::invalidate_cached_transforms", skip_all)]
    fn invalidate_cached_transforms(&self) {
        let Some(root_node) = self.nodes.first() else {
            return;
        };
        root_node.invalidate_cached_transforms(self, false /* ancestors_invalid */);
    }

    fn external_scroll_id_for_scroll_tree_node(
        &self,
        id: ScrollTreeNodeId,
        only_user_scrollable: bool,
    ) -> Option<ExternalScrollId> {
        let mut maybe_node = Some(self.get_node(id));

        while let Some(node) = maybe_node {
            if let SpatialTreeNodeInfo::Scroll(ref info) = node.info &&
                (!only_user_scrollable || info.sensitive_to_user_input())
            {
                return Some(info.external_id);
            }
            maybe_node = node.parent.map(|id| self.get_node(id));
        }

        None
    }
}

/// In order to pretty print the [ScrollTree] structure, we are converting
/// the node list inside the tree to be a adjacency list. The adjacency list
/// then is used for the [ScrollTree::debug_print_traversal] of the tree.
///
/// This preprocessing helps decouples print logic a lot from its construction.
type AdjacencyListForPrint = Vec<Vec<ScrollTreeNodeId>>;

/// Implementation of [ScrollTree] that is related to debugging.
// FIXME: probably we could have a universal trait for this. Especially for
//        structures that utilizes PrintTree.
impl ScrollTree {
    fn nodes_in_adjacency_list(&self) -> AdjacencyListForPrint {
        let mut adjacency_list: AdjacencyListForPrint = vec![Default::default(); self.nodes.len()];

        for (node_index, node) in self.nodes.iter().enumerate() {
            let current_id = ScrollTreeNodeId { index: node_index };
            if let Some(parent_id) = node.parent {
                adjacency_list[parent_id.index].push(current_id);
            }
        }

        adjacency_list
    }

    fn debug_print_traversal(
        &self,
        print_tree: &mut PrintTree,
        current_id: ScrollTreeNodeId,
        adjacency_list: &[Vec<ScrollTreeNodeId>],
    ) {
        for node_id in &adjacency_list[current_id.index] {
            self.nodes[node_id.index].debug_print(print_tree, node_id.index);
            self.debug_print_traversal(print_tree, *node_id, adjacency_list);
        }
        print_tree.end_level();
    }

    /// Print the [ScrollTree]. Particularly, we are printing the node in
    /// preorder traversal. The order of the nodes will depends of the
    /// index of a node in the [ScrollTree] which corresponds to the
    /// declarations of the nodes.
    // TODO(stevennovaryo): add information about which fragment that
    //                      defines this node.
    pub fn debug_print(&self) {
        let mut print_tree = PrintTree::new("Scroll Tree");

        let adj_list = self.nodes_in_adjacency_list();
        let root_id = ScrollTreeNodeId { index: 0 };

        self.nodes[root_id.index].debug_print(&mut print_tree, root_id.index);
        self.debug_print_traversal(&mut print_tree, root_id, &adj_list);
        print_tree.end_level();
    }
}

/// A bitflags set that represents the paint timing report for a display list.
///
/// <https://www.w3.org/TR/paint-timing/#set-of-previously-reported-paints>
/// Note: Analogous to the document's "set of previously reported paints". It
/// is produced by layout's `mark paint timing` as the report for the current
/// display list. In the specification this is an ordered set of paint-type
/// strings (`"first-paint"`,`"first-contentful-paint"`).
#[derive(Clone, Copy, Debug, Default, Deserialize, MallocSizeOf, PartialEq, Serialize)]
pub struct PaintTimingReport(u8);

bitflags! {
    impl PaintTimingReport: u8 {
        /// Report first paint (the spec's `"first-paint"`).
        const FirstPaint = 1 << 0;
        /// Report first contentful paint (the spec's `"first-contentful-paint"`).
        const FirstContentfulPaint = 1 << 1;
    }
}

/// <https://www.w3.org/TR/paint-timing/#paint-timing-info>
#[derive(Clone, Copy, Debug, Deserialize, MallocSizeOf, PartialEq, Serialize)]
pub struct PaintTimingInfo {
    /// <https://w3c.github.io/paint-timing/#paint-timing-info-rendering-update-end-time>
    pub rendering_update_end_time: CrossProcessInstant,
    /// <https://w3c.github.io/paint-timing/#paint-timing-info-implementation-defined-presentation-time>
    pub implementation_defined_presentation_time: Option<CrossProcessInstant>,
}

impl PaintTimingInfo {
    pub fn now() -> Self {
        Self {
            rendering_update_end_time: CrossProcessInstant::now(),
            implementation_defined_presentation_time: None,
        }
    }

    /// Return a copy of this [`PaintTimingInfo`] with its implementation-defined
    /// presentation time set to `presentation_time`.
    pub fn with_presentation_time(self, presentation_time: CrossProcessInstant) -> Self {
        Self {
            implementation_defined_presentation_time: Some(presentation_time),
            ..self
        }
    }

    /// <https://www.w3.org/TR/paint-timing/#dom-painttimingmixin-painttime>
    pub fn paint_time(&self) -> CrossProcessInstant {
        // The `paintTime` attribute's getter step is to return this's paint
        // timing info's rendering update end time.
        self.rendering_update_end_time
    }

    /// <https://www.w3.org/TR/paint-timing/#dom-painttimingmixin-presentationtime>
    pub fn presentation_time(&self) -> Option<CrossProcessInstant> {
        // The `presentationTime` attribute's getter step, if it exists, is to
        // return this's paint timing info's implementation-defined
        // presentation time.
        self.implementation_defined_presentation_time
    }

    /// <https://www.w3.org/TR/paint-timing/#default-paint-timestamp>
    pub fn default_paint_timestamp(&self) -> CrossProcessInstant {
        // Return paintTimingInfo's implementation-defined presentation time if
        // it is non-null, otherwise paintTimingInfo's rendering update end time.
        self.implementation_defined_presentation_time
            .unwrap_or(self.rendering_update_end_time)
    }
}

/// A data structure which stores `Paint`-side information about
/// display lists sent to `Paint`.
#[derive(Clone, Debug, Deserialize, MallocSizeOf, Serialize)]
pub struct PaintDisplayListInfo {
    /// The WebRender [PipelineId] of this display list.
    pub pipeline_id: PipelineId,

    /// A map of `<iframe>` [`PipelineId`]s to their rectangle and containing [`ScrollTreeNodeId`].
    /// This can be used to translate from coordinates within an `<iframe>` to root WebView
    /// coordinates.
    pub iframes: FxHashMap<PipelineId, (ScrollTreeNodeId, LayoutRect)>,

    /// The [`ViewportDetails`] that describe the viewport in the script/layout thread at
    /// the time this display list was created.
    pub viewport_details: ViewportDetails,

    /// The size of this display list's content.
    pub content_size: LayoutSize,

    /// The epoch of the display list.
    pub epoch: Epoch,

    /// Which of the lists of its layout this is. A [`PropertyUpdate`] names it.
    pub list_number: u64,

    /// A ScrollTree used by `Paint` to scroll the contents of the
    /// display list.
    pub scroll_tree: ScrollTree,

    /// The `ScrollTreeNodeId` of the root reference frame of this info's scroll
    /// tree.
    pub root_reference_frame_id: ScrollTreeNodeId,

    /// The `ScrollTreeNodeId` of the topmost scrolling frame of this info's scroll
    /// tree.
    pub root_scroll_node_id: ScrollTreeNodeId,

    /// Whether the first layout or a subsequent (incremental) layout triggered this
    /// display list creation.
    pub first_reflow: bool,

    /// The paint-timing report for this display list.
    pub paint_timing_report: PaintTimingReport,

    /// The [`PaintTimingInfo`] for this display list.
    pub paint_timing_info: PaintTimingInfo,

    /// New largest-contentful-paint candidate in this display list, if any.
    /// The pair is the candidate's id and its reported area.
    pub lcp_candidate: Option<(LCPCandidateID, usize)>,

    /// The Container Timing updates produced by this display list, if any. Only the IDs
    /// travel here: the records themselves go straight from layout to script, and paint's
    /// sole job is to hand these IDs back once the frame has actually been composited.
    /// <https://wicg.github.io/container-timing/>
    pub container_timing_candidates: Vec<ContainerTimingID>,

    /// If this display list contains a blinking caret, this value will be filled with its animation
    /// key and original color value so that the painter can animate the caret.
    pub caret_property_binding: Option<(PropertyBindingKey<ColorF>, ColorF)>,

    /// What a listener on the window, the document or its root element could prevent, so that
    /// `Paint` may scroll nowhere in the document until script has had the event
    /// (`docs/design/wheel-without-script.md`). Listeners on other elements are said by the
    /// hit test items.
    pub blocks_everywhere: ScriptBlocks,

    /// Whether the page waits for something that will change the sizes of its boxes: pictures
    /// that are content. A step of a wheel that finds nothing to scroll then waits a moment.
    pub layout_outstanding: bool,

    /// What layout counted for painting: only the clips, [`DisplayListDepth::walks`] and
    /// [`DisplayListDepth::work`]. Of use only if layout is in the same process. Otherwise painting
    /// takes what the first process counted itself.
    pub depth: DisplayListDepth,
}

impl PaintDisplayListInfo {
    /// Create a new PaintDisplayListInfo with the root reference frame
    /// and scroll frame already added to the scroll tree.
    pub fn new(
        viewport_details: ViewportDetails,
        content_rect: LayoutRect,
        pipeline_id: PipelineId,
        epoch: Epoch,
        viewport_scroll_sensitivity: AxesScrollSensitivity,
        first_reflow: bool,
    ) -> Self {
        let mut scroll_tree = ScrollTree::default();
        let root_reference_frame_id = scroll_tree.add_scroll_tree_node(
            None,
            SpatialTreeNodeInfo::ReferenceFrame(ReferenceFrameNodeInfo {
                origin: Default::default(),
                frame_origin_for_query: Default::default(),
                transform_style: TransformStyle::Flat,
                transform: FastLayoutTransform::identity(),
                kind: ReferenceFrameKind::default(),
                binding: None,
            }),
        );
        let root_scroll_node_id = scroll_tree.add_scroll_tree_node(
            Some(root_reference_frame_id),
            SpatialTreeNodeInfo::Scroll(ScrollableNodeInfo {
                external_id: ExternalScrollId(0, pipeline_id),
                content_rect,
                clip_rect: LayoutRect::from_origin_and_size(
                    LayoutPoint::zero(),
                    viewport_details.layout_size(),
                ),
                scroll_sensitivity: viewport_scroll_sensitivity,
                touch_action: TouchAction::Auto,
                scrollbar_widths: Default::default(),
                offset: LayoutVector2D::zero(),
                offset_changed: Cell::new(false),
            }),
        );

        PaintDisplayListInfo {
            pipeline_id,
            iframes: Default::default(),
            viewport_details,
            content_size: content_rect.size(),
            epoch,
            list_number: 0,
            scroll_tree,
            root_reference_frame_id,
            root_scroll_node_id,
            first_reflow,
            lcp_candidate: None,
            container_timing_candidates: Vec::new(),
            paint_timing_report: PaintTimingReport::default(),
            paint_timing_info: PaintTimingInfo::now(),
            caret_property_binding: Default::default(),
            blocks_everywhere: Default::default(),
            layout_outstanding: false,
            depth: Default::default(),
        }
    }

    /// Find the [`ExternalScrollId`] of the scroll node identified by the given
    /// [`ScrollTreeNodeId`]. This will walk up the tree to find the first inclusive
    /// ancestor scroll node.
    ///
    /// If `only_user_scrollable` is true, this will look up the tree for the first
    /// node sensitive to user input, which means that `overflow: hidden` nodes will
    /// be skipped.
    pub fn external_scroll_id_for_scroll_tree_node(
        &self,
        id: ScrollTreeNodeId,
        only_user_scrollable: bool,
    ) -> ExternalScrollId {
        self.scroll_tree
            .external_scroll_id_for_scroll_tree_node(id, only_user_scrollable)
            .unwrap_or(ExternalScrollId(0, self.pipeline_id))
    }
}

#[cfg(test)]
mod property_update_tests {
    use webrender_api::units::{LayoutRect, LayoutTransform, LayoutVector2D};
    use webrender_api::{PipelineId, PropertyBindingKey};

    use super::*;

    /// A tree with its root frame bound, whose page can scroll 900 down.
    fn info() -> PaintDisplayListInfo {
        let mut info = PaintDisplayListInfo::new(
            Default::default(),
            LayoutRect::from_size((100., 1000.).into()),
            PipelineId(1, 1),
            Epoch(1),
            AxesScrollSensitivity {
                x: ScrollType::InputEvents | ScrollType::Script,
                y: ScrollType::InputEvents | ScrollType::Script,
            },
            false,
        );
        if let SpatialTreeNodeInfo::ReferenceFrame(frame) = &mut info.scroll_tree.nodes[0].info {
            frame.binding = Some(0);
        }
        if let SpatialTreeNodeInfo::Scroll(scroll) = &mut info.scroll_tree.nodes[1].info {
            scroll.clip_rect = LayoutRect::from_size((100., 100.).into());
        }
        info
    }

    #[test]
    fn values_without_a_place_are_left_out() {
        let info = info();
        let mut not_a_number = LayoutTransform::identity();
        not_a_number.m41 = f32::NAN;
        let good = LayoutTransform::translation(1., 2., 0.);
        let mut update = PropertyUpdate {
            // Place 1 is a scroll node, place 7 is none.
            transforms: vec![(1, good), (7, good), (0, not_a_number)],
            opacities: vec![(MOST_PROPERTY_UPDATES, 0.5), (0, f32::NAN)],
            scrolling_areas: vec![(0, LayoutRect::zero()), (7, LayoutRect::zero())],
        };
        update.keep_what_has_a_place(&info.scroll_tree);
        assert!(update.is_empty());

        let mut update = PropertyUpdate {
            transforms: vec![(0, good)],
            opacities: vec![(3, 7.)],
            scrolling_areas: Vec::new(),
        };
        update.keep_what_has_a_place(&info.scroll_tree);
        assert_eq!(update.transforms.len(), 1);
        assert_eq!(update.opacities, vec![(3, 1.)]);
    }

    #[test]
    fn a_binding_number_too_high_for_a_key_has_no_place() {
        let mut info = info();
        if let SpatialTreeNodeInfo::ReferenceFrame(frame) = &mut info.scroll_tree.nodes[0].info {
            frame.binding = Some(MOST_PROPERTY_UPDATES);
        }
        let mut update = PropertyUpdate {
            transforms: vec![(0, LayoutTransform::identity())],
            ..Default::default()
        };
        update.keep_what_has_a_place(&info.scroll_tree);
        assert!(update.is_empty());
    }

    #[test]
    fn a_later_update_replaces_the_values_of_the_same_places() {
        let mut update = PropertyUpdate {
            opacities: vec![(0, 0.1), (1, 0.2)],
            ..Default::default()
        };
        update.merge(PropertyUpdate {
            opacities: vec![(1, 0.3), (2, 0.4)],
            ..Default::default()
        });
        assert_eq!(update.opacities, vec![(0, 0.1), (1, 0.3), (2, 0.4)]);
        assert!(!update.is_too_large());
        update.merge(PropertyUpdate {
            opacities: (3..=MOST_PROPERTY_UPDATES)
                .map(|number| (number, 0.5))
                .collect(),
            ..Default::default()
        });
        assert!(update.is_too_large());
    }

    #[test]
    fn a_shrunk_area_moves_its_node_back() {
        let mut info = info();
        let external_id = ExternalScrollId(0, PipelineId(1, 1));
        info.scroll_tree
            .set_scroll_offset_for_node_with_external_scroll_id(
                external_id,
                LayoutVector2D::new(0., 900.),
                ScrollType::Script,
            );
        let mut shrink = |height: f32| {
            info.scroll_tree.apply_property_update(&PropertyUpdate {
                scrolling_areas: vec![(1, LayoutRect::from_size((100., height).into()))],
                ..Default::default()
            })
        };
        assert_eq!(
            shrink(500.),
            vec![(external_id, LayoutVector2D::new(0., 400.))]
        );
        // Also when nothing is left to scroll.
        assert_eq!(shrink(100.), vec![(external_id, LayoutVector2D::zero())]);
        assert_eq!(shrink(100.), vec![]);
    }

    #[test]
    fn no_two_pipelines_share_a_binding_key() {
        let key = |namespace, index, number| {
            property_binding_key::<f32>(PipelineId(namespace, index), number)
                .map(|key: PropertyBindingKey<f32>| (key.id.namespace.0, key.id.uid))
        };
        assert_ne!(key(1, 1, 0), key(1, 0x1_0001, 0));
        assert_ne!(key(1, 1, 0), key(2, 1, 0));
        assert_ne!(key(1, 1, 0), key(1, 1, 1));
        assert!(key(1, u32::MAX, MOST_PROPERTY_UPDATES - 1).is_some());
        assert_eq!(key(1, 1, MOST_PROPERTY_UPDATES), None);
        assert_eq!(key(1 << 21, 1, 0), None);
    }
}
