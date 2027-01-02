/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::cell::Cell;

use euclid::Size2D;
use paint_api::display_list::{
    AxesScrollSensitivity, ScrollTree, ScrollType, ScrollableNodeInfo, SpatialTreeNodeInfo,
    TouchAction,
};
use servo_base::id::ScrollTreeNodeId;
use webrender_api::units::LayoutVector2D;
use webrender_api::{ExternalScrollId, PipelineId, ScrollLocation};

fn add_mock_scroll_node(tree: &mut ScrollTree) -> (ScrollTreeNodeId, ExternalScrollId) {
    let pipeline_id = PipelineId(0, 0);
    let num_nodes = tree.nodes.len();
    let parent = if num_nodes > 0 {
        Some(ScrollTreeNodeId {
            index: num_nodes - 1,
        })
    } else {
        None
    };

    let external_id = ExternalScrollId(num_nodes as u64, pipeline_id);
    let scroll_node_id = tree.add_scroll_tree_node(
        parent,
        SpatialTreeNodeInfo::Scroll(ScrollableNodeInfo {
            external_id,
            content_rect: Size2D::new(200.0, 200.0).into(),
            clip_rect: Size2D::new(100.0, 100.0).into(),
            scroll_sensitivity: AxesScrollSensitivity {
                x: ScrollType::Script | ScrollType::InputEvents,
                y: ScrollType::Script | ScrollType::InputEvents,
            },
            touch_action: TouchAction::Auto,
            scrollbar_widths: Default::default(),
            offset: LayoutVector2D::zero(),
            offset_changed: Cell::new(false),
        }),
    );
    (scroll_node_id, external_id)
}

#[test]
fn test_scroll_tree_simple_scroll() {
    let mut scroll_tree = ScrollTree::default();
    let (id, external_id) = add_mock_scroll_node(&mut scroll_tree);

    let (scrolled_id, offset) = scroll_tree
        .scroll_node_or_ancestor(
            external_id,
            ScrollLocation::Delta(LayoutVector2D::new(20.0, 40.0)),
            ScrollType::Script,
        )
        .unwrap();
    let expected_offset = LayoutVector2D::new(20.0, 40.0);
    assert_eq!(scrolled_id, external_id);
    assert_eq!(offset, expected_offset);
    assert_eq!(scroll_tree.get_node(id).offset(), Some(expected_offset));

    let (scrolled_id, offset) = scroll_tree
        .scroll_node_or_ancestor(
            external_id,
            ScrollLocation::Delta(LayoutVector2D::new(-20.0, -40.0)),
            ScrollType::Script,
        )
        .unwrap();
    let expected_offset = LayoutVector2D::new(0.0, 0.0);
    assert_eq!(scrolled_id, external_id);
    assert_eq!(offset, expected_offset);
    assert_eq!(scroll_tree.get_node(id).offset(), Some(expected_offset));

    // Scroll offsets must be positive.
    let result = scroll_tree.scroll_node_or_ancestor(
        external_id,
        ScrollLocation::Delta(LayoutVector2D::new(-20.0, -40.0)),
        ScrollType::Script,
    );
    assert!(result.is_none());
    assert_eq!(
        scroll_tree.get_node(id).offset(),
        Some(LayoutVector2D::new(0.0, 0.0))
    );
}

#[test]
fn test_scroll_tree_simple_scroll_chaining() {
    let mut scroll_tree = ScrollTree::default();

    let pipeline_id = PipelineId(0, 0);
    let (parent_id, parent_external_id) = add_mock_scroll_node(&mut scroll_tree);

    let unscrollable_external_id = ExternalScrollId(100 as u64, pipeline_id);
    let unscrollable_child_id = scroll_tree.add_scroll_tree_node(
        Some(parent_id),
        SpatialTreeNodeInfo::Scroll(ScrollableNodeInfo {
            external_id: unscrollable_external_id,
            content_rect: Size2D::new(100.0, 100.0).into(),
            clip_rect: Size2D::new(100.0, 100.0).into(),
            scroll_sensitivity: AxesScrollSensitivity {
                x: ScrollType::Script | ScrollType::InputEvents,
                y: ScrollType::Script | ScrollType::InputEvents,
            },
            touch_action: TouchAction::Auto,
            scrollbar_widths: Default::default(),
            offset: LayoutVector2D::zero(),
            offset_changed: Cell::new(false),
        }),
    );

    let (scrolled_id, offset) = scroll_tree
        .scroll_node_or_ancestor(
            unscrollable_external_id,
            ScrollLocation::Delta(LayoutVector2D::new(20.0, 40.0)),
            ScrollType::Script,
        )
        .unwrap();
    let expected_offset = LayoutVector2D::new(20.0, 40.0);
    assert_eq!(scrolled_id, parent_external_id);
    assert_eq!(offset, expected_offset);
    assert_eq!(
        scroll_tree.get_node(parent_id).offset(),
        Some(expected_offset)
    );

    let (scrolled_id, offset) = scroll_tree
        .scroll_node_or_ancestor(
            unscrollable_external_id,
            ScrollLocation::Delta(LayoutVector2D::new(10.0, 15.0)),
            ScrollType::Script,
        )
        .unwrap();
    let expected_offset = LayoutVector2D::new(30.0, 55.0);
    assert_eq!(scrolled_id, parent_external_id);
    assert_eq!(offset, expected_offset);
    assert_eq!(
        scroll_tree.get_node(parent_id).offset(),
        Some(expected_offset)
    );
    assert_eq!(
        scroll_tree.get_node(unscrollable_child_id).offset(),
        Some(LayoutVector2D::zero())
    );
}

#[test]
fn test_scroll_tree_chain_when_at_extent() {
    let mut scroll_tree = ScrollTree::default();

    let (parent_id, parent_external_id) = add_mock_scroll_node(&mut scroll_tree);
    let (child_id, child_external_id) = add_mock_scroll_node(&mut scroll_tree);

    let (scrolled_id, offset) = scroll_tree
        .scroll_node_or_ancestor(child_external_id, ScrollLocation::End, ScrollType::Script)
        .unwrap();

    let expected_offset = LayoutVector2D::new(0.0, 100.0);
    assert_eq!(scrolled_id, child_external_id);
    assert_eq!(offset, expected_offset);
    assert_eq!(
        scroll_tree.get_node(child_id).offset(),
        Some(expected_offset)
    );

    // The parent will have scrolled because the child is already at the extent
    // of its scroll area in the y axis.
    let (scrolled_id, offset) = scroll_tree
        .scroll_node_or_ancestor(
            child_external_id,
            ScrollLocation::Delta(LayoutVector2D::new(0.0, 10.0)),
            ScrollType::Script,
        )
        .unwrap();
    let expected_offset = LayoutVector2D::new(0.0, 10.0);
    assert_eq!(scrolled_id, parent_external_id);
    assert_eq!(offset, expected_offset);
    assert_eq!(
        scroll_tree.get_node(parent_id).offset(),
        Some(expected_offset)
    );
}

#[test]
fn test_scroll_tree_chain_through_overflow_hidden() {
    let mut scroll_tree = ScrollTree::default();

    // Create a tree with a scrollable leaf, but make its `scroll_sensitivity`
    // reflect `overflow: hidden` ie not responsive to non-script scroll events.
    let (parent_id, parent_external_id) = add_mock_scroll_node(&mut scroll_tree);
    let (overflow_hidden_id, overflow_hidden_external_id) = add_mock_scroll_node(&mut scroll_tree);
    let node = scroll_tree.get_node_mut(overflow_hidden_id);

    if let SpatialTreeNodeInfo::Scroll(ref mut scroll_node_info) = node.info {
        scroll_node_info.scroll_sensitivity = AxesScrollSensitivity {
            x: ScrollType::Script,
            y: ScrollType::Script,
        };
    }

    let (scrolled_id, offset) = scroll_tree
        .scroll_node_or_ancestor(
            overflow_hidden_external_id,
            ScrollLocation::Delta(LayoutVector2D::new(20.0, 40.0)),
            ScrollType::InputEvents,
        )
        .unwrap();
    let expected_offset = LayoutVector2D::new(20.0, 40.0);
    assert_eq!(scrolled_id, parent_external_id);
    assert_eq!(offset, expected_offset);
    assert_eq!(
        scroll_tree.get_node(parent_id).offset(),
        Some(expected_offset)
    );
    assert_eq!(
        scroll_tree.get_node(overflow_hidden_id).offset(),
        Some(LayoutVector2D::new(0.0, 0.0))
    );
}

#[test]
fn test_scrollable_node_or_ancestor() {
    let mut scroll_tree = ScrollTree::default();
    let (_, parent) = add_mock_scroll_node(&mut scroll_tree);
    let (_, child) = add_mock_scroll_node(&mut scroll_tree);
    // Each mock node can go both ways. The inner one is chosen, also at its end.
    assert_eq!(
        scroll_tree.scrollable_node_or_ancestor(child),
        Some((child, true, true))
    );
    scroll_tree.set_scroll_offset_for_node_with_external_scroll_id(
        child,
        LayoutVector2D::new(100.0, 100.0),
        ScrollType::Script,
    );
    assert_eq!(
        scroll_tree.scrollable_node_or_ancestor(child),
        Some((child, true, true))
    );
    assert_eq!(
        scroll_tree.scrollable_node_or_ancestor(parent),
        Some((parent, true, true))
    );
}

#[test]
fn test_scroll_target_counts_what_is_pending_and_moves_nothing() {
    let mut scroll_tree = ScrollTree::default();
    let (parent_id, parent) = add_mock_scroll_node(&mut scroll_tree);
    let (child_id, child) = add_mock_scroll_node(&mut scroll_tree);
    let down = |y| LayoutVector2D::new(0.0, y);
    let target = |pending_for_child: Option<f32>| {
        scroll_tree.scroll_target(child, down(60.0), ScrollType::InputEvents, |node| {
            pending_for_child.filter(|_| node == child).map(down)
        })
    };

    // Each node can go 100 down. The child takes the step from where it is, or from where
    // it is going.
    assert_eq!(target(None), Some((child, down(60.0))));
    assert_eq!(target(Some(30.0)), Some((child, down(90.0))));
    assert_eq!(target(Some(60.0)), Some((child, down(100.0))));
    // A child that is on its way to its end passes the step on to its parent, also when the
    // content has shrunk since it set out.
    assert_eq!(target(Some(100.0)), Some((parent, down(60.0))));
    assert_eq!(target(Some(130.0)), Some((parent, down(60.0))));
    assert_eq!(scroll_tree.get_node(child_id).offset(), Some(down(0.0)));
    assert_eq!(scroll_tree.get_node(parent_id).offset(), Some(down(0.0)));

    // Nothing can go up from the start.
    assert_eq!(
        scroll_tree.scroll_target(child, down(-60.0), ScrollType::InputEvents, |_| None),
        None
    );

    // A child that has arrived at its end passes the step on too.
    scroll_tree.set_scroll_offset_for_node_with_external_scroll_id(
        child,
        down(100.0),
        ScrollType::Script,
    );
    assert_eq!(
        scroll_tree.scroll_target(child, down(60.0), ScrollType::InputEvents, |_| None),
        Some((parent, down(60.0)))
    );
}

#[test]
fn test_reachable_offset_is_clamped_and_moves_nothing() {
    let mut scroll_tree = ScrollTree::default();
    let (_, parent) = add_mock_scroll_node(&mut scroll_tree);
    let (child_id, child) = add_mock_scroll_node(&mut scroll_tree);
    let down = |y| LayoutVector2D::new(0.0, y);

    // Each node can go 100 down. What one cannot reach is not passed on.
    assert_eq!(
        scroll_tree.reachable_offset(child, down(60.0), ScrollType::Script),
        Some((down(0.0), down(60.0)))
    );
    assert_eq!(
        scroll_tree.reachable_offset(child, down(160.0), ScrollType::Script),
        Some((down(0.0), down(100.0)))
    );
    assert_eq!(
        scroll_tree.reachable_offset(parent, down(-5.0), ScrollType::Script),
        Some((down(0.0), down(0.0)))
    );
    assert_eq!(scroll_tree.get_node(child_id).offset(), Some(down(0.0)));
}
