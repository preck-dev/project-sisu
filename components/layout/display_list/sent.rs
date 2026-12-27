// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What is kept of the last display list sent to `Paint`, to know whether a new one says anything
//! that the old one did not. If it says nothing new, it is not sent and `Paint` keeps the old one.

use std::cell::RefCell;
use std::fmt::{self, Debug, Write};
use std::hash::{DefaultHasher, Hash, Hasher};

use paint_api::display_list::{PaintDisplayListInfo, SpatialTreeNodeInfo};
use webrender_api::DisplayListPayload;

/// Hashes of a display list and of the information that goes with it.
#[derive(PartialEq)]
pub(crate) struct DisplayListHash {
    pub items: u64,
    pub info: u64,
}

impl DisplayListHash {
    pub(crate) fn new(info: &PaintDisplayListInfo, payload: &DisplayListPayload) -> Self {
        let mut items = DefaultHasher::new();
        payload.items_data.hash(&mut items);
        payload.spatial_tree.hash(&mut items);

        let mut hashed_info = HashWriter(DefaultHasher::new());
        write_info(&mut hashed_info, info).expect("Writing to a hasher cannot fail");

        Self {
            items: items.finish(),
            info: hashed_info.0.finish(),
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

#[cfg(test)]
mod tests {
    use paint_api::display_list::{
        AxesScrollSensitivity, PaintDisplayListInfo, PaintTimingReport, ScrollType,
    };
    use servo_base::Epoch;
    use servo_base::id::{ContainerTimingID, LCPCandidateID};
    use webrender_api::PipelineId;
    use webrender_api::units::LayoutRect;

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

struct HashWriter(DefaultHasher);

impl Write for HashWriter {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        self.0.write(text.as_bytes());
        Ok(())
    }
}

/// Every field is named, so that a new one is not left out without somebody deciding it.
fn write_info(out: &mut impl Write, info: &PaintDisplayListInfo) -> fmt::Result {
    let PaintDisplayListInfo {
        pipeline_id,
        iframes,
        viewport_details,
        content_size,
        scroll_tree,
        root_reference_frame_id,
        root_scroll_node_id,
        caret_property_binding,
        depth,
        // Only read for a paint metric, and a list that reports one is sent. It changes with the
        // second stacking context tree, whatever that one shows.
        first_reflow: _,
        // These two are of the list that is being sent, not of what it shows.
        epoch: _,
        paint_timing_info: _,
        // A list that has something to report is sent whatever it shows.
        paint_timing_report: _,
        lcp_candidate: _,
        container_timing_candidates: _,
    } = info;
    write_debug(
        out,
        (
            pipeline_id,
            iframes,
            viewport_details,
            content_size,
            root_reference_frame_id,
            root_scroll_node_id,
            caret_property_binding,
            depth,
        ),
    )?;

    // Not how far a node is scrolled: `Paint` keeps its own offsets when a new list arrives.
    for node in &scroll_tree.nodes {
        write_debug(out, node.parent)?;
        match &node.info {
            SpatialTreeNodeInfo::ReferenceFrame(frame) => write_debug(
                out,
                (
                    frame.origin,
                    frame.frame_origin_for_query,
                    frame.transform_style,
                    frame.transform.to_transform(),
                    frame.kind,
                ),
            )?,
            SpatialTreeNodeInfo::Scroll(scroll) => write_debug(
                out,
                (
                    scroll.external_id,
                    scroll.content_rect,
                    scroll.clip_rect,
                    scroll.scroll_sensitivity,
                    scroll.touch_action,
                ),
            )?,
            SpatialTreeNodeInfo::Sticky(sticky) => write_debug(out, sticky)?,
        }
    }
    Ok(())
}

fn write_debug(out: &mut impl Write, value: impl Debug) -> fmt::Result {
    write!(out, "{value:?};")
}
