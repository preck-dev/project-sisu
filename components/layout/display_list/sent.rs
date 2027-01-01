// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What is kept of the last display list sent to `Paint`, to know whether a new one says anything
//! that the old one did not. If it says nothing new, it is not sent and `Paint` keeps the old one.

use std::cell::RefCell;
use std::hash::{Hash, Hasher};

use paint_api::display_list::{PaintDisplayListInfo, SpatialTreeNodeInfo};
use rustc_hash::FxHasher;
use serde::Serialize;
use webrender_api::DisplayListPayload;

/// Hashes of a display list and of the information that goes with it.
#[derive(PartialEq)]
pub(crate) struct DisplayListHash {
    pub items: u64,
    pub info: u64,
}

impl DisplayListHash {
    pub(crate) fn new(info: &PaintDisplayListInfo, payload: &DisplayListPayload) -> Self {
        // Every list is hashed, also one of megabytes that an animation brings at each frame, so
        // the hash is a fast one. A page that makes two of its lists collide only stops its own
        // picture.
        let mut items = FxHasher::default();
        payload.items_data.hash(&mut items);
        payload.spatial_tree.hash(&mut items);

        let mut hashed_info = FxHasher::default();
        info_bytes(info).hash(&mut hashed_info);

        Self {
            items: items.finish(),
            info: hashed_info.finish(),
        }
    }

    /// Whether `Paint` has to get the list of this hash: it has something to report about the
    /// list, or the list is not what `last` was.
    pub(crate) fn is_news(&self, info: &PaintDisplayListInfo, last: Option<&Self>) -> bool {
        !info.paint_timing_report.is_empty() ||
            info.lcp_candidate.is_some() ||
            !info.container_timing_candidates.is_empty() ||
            last != Some(self)
    }
}

/// The hash of the last display list sent to `Paint`, if a new one can be compared with it.
#[derive(Default)]
pub(crate) struct LastSent(RefCell<Option<DisplayListHash>>);

impl LastSent {
    /// Whether the list of `hash` has to be sent. It is then the one to compare the next with.
    pub(crate) fn offer(&self, hash: DisplayListHash, info: &PaintDisplayListInfo) -> bool {
        let news = hash.is_news(info, self.0.borrow().as_ref());
        if news {
            *self.0.borrow_mut() = Some(hash);
        }
        news
    }

    /// The next list is sent, whatever it shows.
    pub(crate) fn forget(&self) {
        self.0.take();
    }
}

/// What the information says, as bytes. Not as text: formatting the numbers of a long scroll tree
/// cost more than hashing them.
///
/// Every field is named, so that a new one is not left out without somebody deciding it.
fn info_bytes(info: &PaintDisplayListInfo) -> Vec<u8> {
    let PaintDisplayListInfo {
        pipeline_id,
        iframes,
        viewport_details,
        content_size,
        scroll_tree,
        root_reference_frame_id,
        root_scroll_node_id,
        caret_property_binding,
        blocks_everywhere,
        layout_outstanding,
        depth,
        // Only read for a paint metric, and a list that reports one is sent. It changes with the
        // second stacking context tree, whatever that one shows.
        first_reflow: _,
        // These two are of the list that is being sent, not of what it shows.
        epoch: _,
        list_number: _,
        paint_timing_info: _,
        // A list that has something to report is sent whatever it shows.
        paint_timing_report: _,
        lcp_candidate: _,
        container_timing_candidates: _,
    } = info;
    let mut out = Vec::new();
    append(
        &mut out,
        (
            pipeline_id,
            iframes,
            viewport_details,
            content_size,
            root_reference_frame_id,
            root_scroll_node_id,
            caret_property_binding,
            blocks_everywhere,
            layout_outstanding,
            depth,
        ),
    );

    // Not how far a node is scrolled: `Paint` keeps its own offsets when a new list arrives.
    // The number before the fields of a node says of which kind the node is.
    for node in &scroll_tree.nodes {
        append(&mut out, node.parent);
        match &node.info {
            SpatialTreeNodeInfo::ReferenceFrame(frame) => append(
                &mut out,
                (
                    0u8,
                    frame.origin,
                    frame.frame_origin_for_query,
                    frame.transform_style,
                    frame.transform.to_transform(),
                    frame.kind,
                    frame.binding,
                ),
            ),
            SpatialTreeNodeInfo::Scroll(scroll) => append(
                &mut out,
                (
                    1u8,
                    scroll.external_id,
                    scroll.content_rect,
                    scroll.clip_rect,
                    scroll.scroll_sensitivity,
                    scroll.touch_action,
                ),
            ),
            SpatialTreeNodeInfo::Sticky(sticky) => append(&mut out, (2u8, sticky)),
        }
    }
    out
}

fn append(out: &mut Vec<u8>, value: impl Serialize) {
    *out =
        postcard::to_extend(&value, std::mem::take(out)).expect("Writing to a vector cannot fail");
}

#[cfg(test)]
mod tests {
    use paint_api::display_list::{
        AxesScrollSensitivity, PaintDisplayListInfo, PaintTimingReport, ScrollType,
        SpatialTreeNodeInfo,
    };
    use servo_base::Epoch;
    use servo_base::id::{ContainerTimingID, LCPCandidateID};
    use webrender_api::units::LayoutRect;
    use webrender_api::{DisplayListPayload, PipelineId};

    use super::{DisplayListHash, LastSent};

    fn info() -> PaintDisplayListInfo {
        PaintDisplayListInfo::new(
            Default::default(),
            LayoutRect::zero(),
            PipelineId::dummy(),
            Epoch(1),
            AxesScrollSensitivity {
                x: ScrollType::Script,
                y: ScrollType::Script,
            },
            false,
        )
    }

    fn payload() -> DisplayListPayload {
        DisplayListPayload {
            items_data: vec![1; 100],
            spatial_tree: vec![2; 10],
        }
    }

    #[test]
    fn a_change_in_the_items_or_the_spatial_tree_is_news() {
        let hash = |payload: &DisplayListPayload| DisplayListHash::new(&info(), payload);
        assert!(hash(&payload()) == hash(&payload()));

        let mut other_item = payload();
        other_item.items_data[50] = 3;
        assert!(hash(&other_item) != hash(&payload()));

        let mut other_node = payload();
        other_node.spatial_tree[5] = 3;
        assert!(hash(&other_node) != hash(&payload()));
    }

    #[test]
    fn a_change_in_the_information_is_news_unless_it_is_only_of_the_sending() {
        let hash = |info: &PaintDisplayListInfo| DisplayListHash::new(info, &payload());

        let mut next = info();
        next.epoch = Epoch(2);
        next.first_reflow = !next.first_reflow;
        assert!(hash(&next) == hash(&info()));

        let mut longer = info();
        longer.content_size.height = 1.;
        assert!(hash(&longer) != hash(&info()));

        let mut blocking = info();
        blocking.blocks_everywhere.wheel = true;
        assert!(hash(&blocking) != hash(&info()));

        let mut waiting = info();
        waiting.layout_outstanding = true;
        assert!(hash(&waiting) != hash(&info()));

        let mut with_frame = info();
        let node = with_frame.root_scroll_node_id;
        with_frame
            .iframes
            .insert(PipelineId::dummy(), (node, LayoutRect::zero()));
        assert!(hash(&with_frame) != hash(&info()));

        let mut moved = info();
        match &mut moved.scroll_tree.nodes[0].info {
            SpatialTreeNodeInfo::ReferenceFrame(frame) => frame.origin.x = 1.,
            _ => unreachable!("The first node is the root reference frame"),
        }
        assert!(hash(&moved) != hash(&info()));
    }

    #[test]
    fn the_same_list_is_news_again_once_the_last_one_is_forgotten() {
        let last = LastSent::default();
        let news = || last.offer(DisplayListHash { items: 1, info: 2 }, &info());
        assert!(news());
        assert!(!news());
        last.forget();
        assert!(news());
    }

    #[test]
    fn a_list_with_something_to_report_is_news_though_it_is_the_same() {
        let hash = DisplayListHash { items: 1, info: 2 };
        let news = |info: &PaintDisplayListInfo| hash.is_news(info, Some(&hash));
        assert!(!news(&info()));

        let mut with_paint_metric = info();
        with_paint_metric.paint_timing_report = PaintTimingReport::FirstContentfulPaint;
        assert!(news(&with_paint_metric));

        let mut with_largest_paint = info();
        with_largest_paint.lcp_candidate = Some((LCPCandidateID(1), 100));
        assert!(news(&with_largest_paint));

        let mut with_container = info();
        with_container
            .container_timing_candidates
            .push(ContainerTimingID(1));
        assert!(news(&with_container));
    }
}
