// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};

use accesskit::{Node, Role, TreeInfo, Uuid};
use accesskit_consumer::{NodeRef, Tree, TreeChangeHandler};

use super::*;

mod compared;
mod whole;

/// What a gate holds, in a form that two can be compared in: each tree's root, focus and nodes,
/// and which tree holds which.
type Picture = (
    BTreeMap<Uuid, (NodeId, NodeId, BTreeMap<u64, (Vec<NodeId>, Option<TreeId>)>)>,
    BTreeMap<Uuid, Uuid>,
);

/// The tree of a web view, and the tree of its document, which hangs from it.
const VIEW: TreeId = TreeId(Uuid::from_bytes([1; 16]));
const DOCUMENT: TreeId = TreeId(Uuid::from_bytes([2; 16]));

struct NoChanges;

impl TreeChangeHandler for NoChanges {
    fn node_added(&mut self, _: &NodeRef) {}
    fn node_updated(&mut self, _: &NodeRef, _: &NodeRef) {}
    fn focus_moved(&mut self, _: Option<&NodeRef>, _: Option<&NodeRef>) {}
    fn node_removed(&mut self, _: &NodeRef) {}
}

fn node(children: &[u64], graft: Option<TreeId>) -> Node {
    let mut node = Node::new(Role::GenericContainer);
    if !children.is_empty() {
        node.set_children(children.iter().map(|id| NodeId(*id)).collect::<Vec<_>>());
    }
    if let Some(graft) = graft {
        node.set_tree_id(graft);
    }
    node
}

/// An update with `nodes`, and with the root `root` if it has one.
fn update(id: TreeId, root: Option<u64>, nodes: Vec<(u64, Node)>, focus: u64) -> TreeUpdate {
    TreeUpdate {
        nodes: nodes
            .into_iter()
            .map(|(id, node)| (NodeId(id), node))
            .collect(),
        tree: root.map(|root| TreeInfo {
            root: NodeId(root),
            toolkit_name: None,
            toolkit_version: None,
        }),
        tree_id: id,
        focus: NodeId(focus),
    }
}

/// A window's tree: a button, and the node that the page's tree hangs from if it holds one.
fn window(page: bool, focus: u64) -> TreeUpdate {
    let mut nodes = vec![(2, node(&[], None))];
    if page {
        nodes.push((1, node(&[2, 3], None)));
        nodes.push((3, node(&[], Some(VIEW))));
    } else {
        nodes.push((1, node(&[2], None)));
    }
    update(TreeId::ROOT, Some(1), nodes, focus)
}

/// What the engine says of the web view: its root, and the node the document hangs from.
fn view(focus: u64) -> TreeUpdate {
    update(
        VIEW,
        Some(0),
        vec![(0, node(&[1], None)), (1, node(&[], Some(DOCUMENT)))],
        focus,
    )
}

/// A whole tree of a document.
fn document() -> TreeUpdate {
    update(
        DOCUMENT,
        Some(10),
        vec![(10, node(&[11], None)), (11, node(&[], None))],
        11,
    )
}

/// A change of one node of a document, as the engine sends one: it names the root each time.
fn change() -> TreeUpdate {
    update(DOCUMENT, Some(10), vec![(11, node(&[], None))], 11)
}

/// The reader that the adapters are built on, alone: whether it takes `updates`.
fn the_library_takes(updates: &[TreeUpdate]) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        let mut tree = Tree::new(updates[0].clone(), true);
        for update in &updates[1..] {
            tree.update_and_process_changes(update.clone(), &mut NoChanges);
        }
    }))
    .is_ok()
}

/// The gate takes `good`, and leaves out `bad` after them, which the library would not survive.
fn left_out_after(good: &[TreeUpdate], bad: TreeUpdate) {
    let mut gate = Gate::default();
    for update in good {
        assert!(gate.admit(update), "{update:?}");
    }
    assert!(the_library_takes(good));
    assert!(!gate.admit(&bad), "{bad:?}");
    let mut all = good.to_vec();
    all.push(bad);
    assert!(!the_library_takes(&all));
}

#[test]
fn a_page_that_comes_to_a_window_in_order_is_taken() {
    let updates = [
        window(false, 2),
        window(true, 2),
        view(0),
        document(),
        view(1),
        window(true, 3),
        change(),
        window(false, 2),
        window(true, 2),
        view(0),
        document(),
    ];
    let mut gate = Gate::default();
    for update in &updates {
        assert!(gate.admit(update), "{update:?}");
    }
    assert!(the_library_takes(&updates));
}

/// What ended the program when a tab came back: a change that the page sent before it was
/// moved, ahead of its whole tree.
#[test]
fn a_change_of_a_tree_that_is_not_there_is_left_out() {
    left_out_after(&[window(true, 2), view(0)], change());
}

/// What ended the program when a tab left: the keyboard on a node whose tree is not there.
#[test]
fn the_keyboard_on_a_tree_that_is_not_there_is_left_out() {
    left_out_after(&[window(true, 2)], window(true, 3));
    left_out_after(&[window(true, 2), view(1)], window(true, 3));
    left_out_after(&[window(true, 3 - 1), view(0), window(true, 3)], view(1));
}

#[test]
fn a_tree_without_its_node_in_the_window_is_left_out() {
    left_out_after(&[window(false, 2)], view(0));
    left_out_after(&[window(true, 2)], document());
    // The node went when the tab did; the page's trees are gone with it.
    left_out_after(
        &[window(true, 2), view(0), document(), window(false, 2)],
        change(),
    );
    left_out_after(
        &[window(true, 2), view(0), document(), window(false, 2)],
        view(0),
    );
}

#[test]
fn an_update_that_does_not_hang_together_is_left_out() {
    let good = [window(false, 2)];
    let root = TreeId::ROOT;
    // A node that hangs from nothing.
    left_out_after(&good, update(root, None, vec![(7, node(&[], None))], 2));
    // A child that is not there.
    left_out_after(&good, update(root, None, vec![(1, node(&[2, 7], None))], 2));
    // The focus on nothing.
    left_out_after(&good, update(root, None, vec![], 7));
    // A child named twice.
    left_out_after(&good, update(root, None, vec![(1, node(&[2, 2], None))], 2));
    // A graft node with children.
    left_out_after(
        &good,
        update(
            root,
            None,
            vec![(2, node(&[7], Some(VIEW))), (7, node(&[], None))],
            2,
        ),
    );
    // Two nodes that hold one tree.
    left_out_after(
        &good,
        update(
            root,
            None,
            vec![
                (1, node(&[2, 7], None)),
                (2, node(&[], Some(VIEW))),
                (7, node(&[], Some(VIEW))),
            ],
            1,
        ),
    );
    // A node that is there twice, first as what no node may be.
    left_out_after(
        &good,
        update(
            root,
            None,
            vec![
                (2, node(&[7], Some(VIEW))),
                (2, node(&[], None)),
                (7, node(&[], None)),
            ],
            2,
        ),
    );
    // A root that is not there.
    left_out_after(&good, update(root, Some(9), vec![], 2));
}

/// Nothing that the gate takes ends the program, whatever order it comes in.
#[test]
fn whatever_the_gate_takes_the_library_takes() {
    let mut seed: u64 = 0x2275;
    let mut random = move |below: u64| {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (seed >> 33) % below
    };
    let trees = [TreeId::ROOT, VIEW, DOCUMENT];
    let mut taken = 0;
    for _ in 0..3000 {
        let mut gate = Gate::default();
        let start = window(false, 2);
        assert!(gate.admit(&start));
        let mut updates = vec![start];
        for _ in 0..60 {
            let id = trees[random(3) as usize];
            let mut nodes = Vec::new();
            for _ in 0..random(4) {
                let children: Vec<u64> = (0..random(3)).map(|_| random(6)).collect();
                let graft = (random(4) == 0).then(|| trees[random(3) as usize]);
                let at = random(6);
                nodes.push((at, node(&children, graft)));
            }
            let root = (random(2) == 0).then(|| random(3));
            let next = update(id, root, nodes, random(6));
            if let Ok(fits) = gate.check(&next) {
                gate.note(fits);
                updates.push(next);
                taken += 1;
            }
        }
        assert!(the_library_takes(&updates), "{updates:#?}");
    }
    assert!(taken > 2_000, "{taken}");
}
