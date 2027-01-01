/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::collections::VecDeque;

use euclid::Scale;
use paint_api::display_list::{
    MOST_PROPERTY_UPDATES, PaintTimingInfo, PropertyUpdate, ScriptBlocks, ScrollTree,
};
use paint_api::{CompositionPipeline, PipelineExitSource};
use rustc_hash::FxHashMap;
use servo_base::Epoch;
use servo_base::id::{ContainerTimingID, LCPCandidateID, PipelineId, ScrollTreeNodeId};
use style_traits::CSSPixel;
use webrender_api::units::{DevicePixel, LayoutRect, LayoutTransform, LayoutVector2D};
use webrender_api::{Epoch as WebRenderEpoch, ExternalScrollId, PipelineId as WebRenderPipelineId};

use crate::painter::PaintMetricState;
use crate::web_content_animation::PipelineAnimations;

/// The values that the installed list was given after it arrived, by their places. Taking a
/// message in costs what the message is long: nothing is done with the values until the next
/// frame, and each kind is bounded by [`MOST_PROPERTY_UPDATES`], whatever places are named.
#[derive(Default)]
pub(crate) struct ListValues {
    pub transforms: FxHashMap<usize, LayoutTransform>,
    pub opacities: FxHashMap<usize, f32>,
    /// New scrolling areas, which only the scroll tree keeps.
    scrolling_areas: FxHashMap<usize, LayoutRect>,
    /// Whether the scroll tree and WebRender have yet to get something.
    waiting: bool,
}

impl ListValues {
    /// Takes in `update` for the list `list_number`, if that is the `installed` one. Returns
    /// whether it was taken.
    pub(crate) fn take_in(
        &mut self,
        installed: u64,
        list_number: u64,
        scroll_tree: &ScrollTree,
        mut update: PropertyUpdate,
    ) -> bool {
        // The values are places in one list: in another they would mean other boxes. Lists
        // are numbered from 1, and 0 is installed before the first one.
        if installed == 0 || list_number != installed {
            return false;
        }
        update.keep_what_has_a_place(scroll_tree);
        fn keep<T>(into: &mut FxHashMap<usize, T>, values: Vec<(usize, T)>) {
            for (place, value) in values {
                if into.len() < MOST_PROPERTY_UPDATES || into.contains_key(&place) {
                    into.insert(place, value);
                }
            }
        }
        keep(&mut self.transforms, update.transforms);
        keep(&mut self.opacities, update.opacities);
        keep(&mut self.scrolling_areas, update.scrolling_areas);
        self.waiting = true;
        true
    }

    /// Writes what waits into `scroll_tree`. `None` if nothing waits. Otherwise the nodes that
    /// were moved back, as by [`ScrollTree::apply_property_update`].
    pub(crate) fn apply(
        &mut self,
        scroll_tree: &mut ScrollTree,
    ) -> Option<Vec<(ExternalScrollId, LayoutVector2D)>> {
        if !std::mem::take(&mut self.waiting) {
            return None;
        }
        Some(scroll_tree.apply_property_update(&PropertyUpdate {
            transforms: self.transforms.iter().map(|(k, v)| (*k, *v)).collect(),
            opacities: Vec::new(),
            scrolling_areas: self.scrolling_areas.drain().collect(),
        }))
    }

    /// Whether there are values that a list without them must take away.
    pub(crate) fn is_empty(&self) -> bool {
        self.transforms.is_empty() && self.opacities.is_empty()
    }
}

pub(crate) struct PipelineDetails {
    /// The pipeline associated with this PipelineDetails object.
    pub pipeline: Option<CompositionPipeline>,

    /// The id of the parent pipeline, if any.
    pub parent_pipeline_id: Option<PipelineId>,

    /// The ids of the child pipelines for this pipeline.
    pub children: Vec<PipelineId>,

    /// A map of `<iframe>` [`PipelineId`]s to their rectangle and containing [`ScrollTreeNodeId`].
    /// This can be used to translate from coordinates within an `<iframe>` to root WebView
    /// coordinates.
    pub iframes: FxHashMap<WebRenderPipelineId, (ScrollTreeNodeId, LayoutRect)>,

    /// Whether animations are running
    pub animations_running: bool,

    /// Whether there are animation callbacks
    pub animation_callbacks_running: bool,

    /// Whether to use less resources by stopping animations.
    pub throttled: bool,

    /// The `Paint`-side [ScrollTree]. This is used to allow finding and scrolling
    /// nodes in `Paint` before forwarding new offsets to WebRender.
    pub scroll_tree: ScrollTree,

    /// The scrolls that wait for script anywhere over this pipeline: what the last display
    /// list said, and both before the first one.
    pub blocks_everywhere: ScriptBlocks,

    /// Whether the last display list said that a layout of the page was outstanding.
    pub layout_outstanding: bool,

    /// The paint metric status of the first paint.
    pub first_paint_metric: PaintMetricState,

    /// The paint metric status of the first contentful paint.
    pub first_contentful_paint_metric: PaintMetricState,

    /// LCP candidates waiting to be presented, in order by [WebRenderEpoch]
    pub lcp_candidates: VecDeque<(WebRenderEpoch, (LCPCandidateID, usize), PaintTimingInfo)>,

    /// Container Timing updates waiting to be presented, in order by [WebRenderEpoch].
    pub container_timing_candidates: VecDeque<(WebRenderEpoch, Vec<ContainerTimingID>)>,

    /// The CSS pixel to device pixel scale of the viewport of this pipeline, including
    /// page zoom, but not including any pinch zoom amount. This is used to detect
    /// situations where the current display list is for an old scale.
    pub viewport_scale: Option<Scale<f32, CSSPixel, DevicePixel>>,

    /// Which parts of Servo have reported that this `Pipeline` has exited. Only when all
    /// have done so will it be discarded.
    pub exited: PipelineExitSource,

    /// The [`Epoch`] of the latest display list received for this `Pipeline` or `None` if no
    /// display list has been received.
    pub display_list_epoch: Option<Epoch>,

    /// [`paint_api::display_list::PaintDisplayListInfo::list_number`] of the installed list.
    pub list_number: u64,

    /// The values that the installed list was given after it arrived.
    pub updated_values: ListValues,

    /// Paint-driven animations associated with this [`PipelineDetails`]. Currently only text caret
    /// is handled this way.
    ///
    /// Note: This does not manage animations and transitions from CSS or for user input
    /// interaction.
    pub animations: PipelineAnimations,
}

impl PipelineDetails {
    pub(crate) fn animation_callbacks_running(&self) -> bool {
        self.animation_callbacks_running
    }

    pub(crate) fn animating(&self) -> bool {
        !self.throttled && (self.animation_callbacks_running || self.animations_running)
    }
}

impl PipelineDetails {
    pub(crate) fn new() -> PipelineDetails {
        PipelineDetails {
            pipeline: None,
            parent_pipeline_id: None,
            children: Default::default(),
            iframes: Default::default(),
            blocks_everywhere: ScriptBlocks::ALL,
            layout_outstanding: false,
            viewport_scale: None,
            animations_running: false,
            animation_callbacks_running: false,
            throttled: false,
            scroll_tree: ScrollTree::default(),
            first_paint_metric: PaintMetricState::Waiting,
            first_contentful_paint_metric: PaintMetricState::Waiting,
            lcp_candidates: VecDeque::new(),
            container_timing_candidates: VecDeque::new(),
            exited: PipelineExitSource::empty(),
            display_list_epoch: None,
            list_number: 0,
            updated_values: Default::default(),
            animations: Default::default(),
        }
    }

    /// Whether the list `list_number` is the installed one. Layout sends its last list again,
    /// for a `Paint` that did not get it, and this one needs no second time. Lists are numbered
    /// from 1.
    pub(crate) fn has_list(&self, list_number: u64) -> bool {
        list_number != 0 && self.list_number == list_number
    }

    /// The list is no longer in the scene, so that it is taken when it comes again.
    pub(crate) fn forget_list(&mut self) {
        self.list_number = 0;
        self.updated_values = Default::default();
    }

    pub(crate) fn install_new_scroll_tree_and_iframes(
        &mut self,
        new_scroll_tree: ScrollTree,
        iframes: FxHashMap<WebRenderPipelineId, (ScrollTreeNodeId, LayoutRect)>,
    ) {
        let old_scroll_offsets = self.scroll_tree.scroll_offsets();
        self.scroll_tree = new_scroll_tree;
        self.scroll_tree.set_all_scroll_offsets(&old_scroll_offsets);
        self.iframes = iframes;
    }
}

#[cfg(test)]
mod list_values_tests {
    use paint_api::display_list::{
        AxesScrollSensitivity, PaintDisplayListInfo, ScrollType, SpatialTreeNodeInfo,
    };

    use super::*;

    /// A tree with its root frame bound.
    fn tree() -> ScrollTree {
        let input = ScrollType::InputEvents;
        let mut info = PaintDisplayListInfo::new(
            Default::default(),
            LayoutRect::from_size((100., 1000.).into()),
            WebRenderPipelineId(1, 1),
            Epoch(1),
            AxesScrollSensitivity { x: input, y: input },
            false,
        );
        if let SpatialTreeNodeInfo::ReferenceFrame(frame) = &mut info.scroll_tree.nodes[0].info {
            frame.binding = Some(0);
        }
        info.scroll_tree
    }

    fn values(step: usize) -> PropertyUpdate {
        PropertyUpdate {
            transforms: vec![(0, LayoutTransform::translation(step as f32, 0., 0.))],
            opacities: vec![(0, step as f32 / 1000.)],
            scrolling_areas: Vec::new(),
        }
    }

    #[test]
    fn many_messages_between_two_frames_are_applied_once_with_the_last_values() {
        let mut tree = tree();
        let mut kept = ListValues::default();
        for step in 1..=1000 {
            assert!(kept.take_in(1, 1, &tree, values(step)));
        }
        assert!(kept.apply(&mut tree).is_some());
        assert_eq!(
            kept.transforms.get(&0),
            Some(&LayoutTransform::translation(1000., 0., 0.))
        );
        assert_eq!(kept.opacities.get(&0), Some(&1.));
        assert!(kept.apply(&mut tree).is_none());
    }

    #[test]
    fn values_for_another_list_change_nothing() {
        let tree = tree();
        let mut kept = ListValues::default();
        // An older list, one that was refused, and any number before the first list.
        for (installed, named) in [(2, 1), (2, 3), (0, 0), (0, 1)] {
            assert!(!kept.take_in(installed, named, &tree, values(1)));
        }
        assert!(kept.is_empty());
        assert!(!kept.waiting);
    }

    #[test]
    fn a_list_is_taken_again_only_if_it_is_not_in_the_scene() {
        let mut details = PipelineDetails::new();
        assert!(!details.has_list(0));
        assert!(!details.has_list(1));
        details.list_number = 2;
        assert!(details.has_list(2));
        // One that was refused or lost, after the installed one.
        assert!(!details.has_list(3));
        details.forget_list();
        assert!(!details.has_list(2));
    }

    #[test]
    fn what_many_messages_leave_is_bounded() {
        let mut tree = tree();
        // Places are nodes, and a process can give any number of them a binding.
        let frame = tree.nodes[0].info.clone();
        let root = ScrollTreeNodeId { index: 0 };
        for _ in 1..3 * MOST_PROPERTY_UPDATES {
            tree.add_scroll_tree_node(Some(root), frame.clone());
        }
        let mut kept = ListValues::default();
        for message in 0..3 {
            let first = message * MOST_PROPERTY_UPDATES;
            let update = PropertyUpdate {
                transforms: (first..first + MOST_PROPERTY_UPDATES)
                    .map(|place| (place, LayoutTransform::identity()))
                    .collect(),
                ..Default::default()
            };
            assert!(kept.take_in(1, 1, &tree, update));
        }
        assert_eq!(kept.transforms.len(), MOST_PROPERTY_UPDATES);
    }
}
