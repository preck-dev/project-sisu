// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What is looked at before an update of the accessibility tree is handed over (issue #2275).
//!
//! AccessKit's reader of trees (`accesskit_consumer`), which every adapter is built on, ends the
//! program on an update that does not fit what it holds. [`Gate`] keeps the shape of what was
//! handed over, and says of the next update whether it fits. One that does not is left out.
//!
//! It keeps of a node only its children, its parent and the tree that is grafted onto it, and
//! nothing that a page says, so what it says of a refused update can go into the log.
//!
//! An update is checked by what it changes: the nodes in it, the nodes that go with it and, for
//! a node that moves, the way from it up to the root. The rest of the tree is not walked, so a
//! long page costs no more than a short one (issue #2304).

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};

use accesskit::{NodeId, TreeId, TreeUpdate};

/// How far ahead [`next_match`] looks through two lists of children as they stand. Further on it
/// notes where each child was seen.
const LOOK_AHEAD: usize = 8;

#[derive(Default)]
struct Shape {
    children: Vec<NodeId>,
    graft: Option<TreeId>,
}

#[derive(Default)]
struct Held {
    shape: Shape,
    /// The node that lists this one among its children. The root has none.
    parent: Option<NodeId>,
}

#[derive(Default)]
struct Subtree {
    root: Option<NodeId>,
    focus: Option<NodeId>,
    nodes: HashMap<NodeId, Held>,
    /// The node that holds each tree that hangs from this one.
    grafts: HashMap<TreeId, NodeId>,
}

/// What an update changes of a tree.
struct Change {
    root: NodeId,
    focus: NodeId,
    /// The nodes of the update, as they will be.
    nodes: HashMap<NodeId, Shape>,
    /// The children that a node of the update did not have before, each with that node.
    named: HashMap<NodeId, NodeId>,
    /// The nodes that are no longer in the tree.
    removed: HashSet<NodeId>,
    /// The graft nodes of the update, by the tree that each holds.
    grafts: HashMap<TreeId, NodeId>,
    /// The trees that were held by a node of the update, or by a removed one.
    freed: Vec<TreeId>,
}

/// An update that fits, to be noted with [`Gate::note`] once the reader has taken it, and before
/// anything else is noted: it says what changes in the trees as they were when it was checked.
pub struct Fits {
    id: TreeId,
    change: Change,
    /// The trees whose graft node goes with this update.
    gone: Vec<TreeId>,
}

/// The shape of the trees that a reader holds.
#[derive(Default)]
pub struct Gate {
    trees: HashMap<TreeId, Subtree>,
    /// Which tree holds the graft node of each tree that has one.
    grafted: HashMap<TreeId, TreeId>,
}

/// Where two lists of children that differ at their start go on alike: how many of `before` and
/// how many of `after` come first, or `None` if the lists share nothing from here on. The longer
/// of the two is as short as can be, so finding it costs no more than what is then passed over.
fn next_match(before: &[NodeId], after: &[NodeId]) -> Option<(usize, usize)> {
    let end = before.len().max(after.len());
    // Most changes are of a few children.
    for far in 1..=LOOK_AHEAD.min(end) {
        if let Some(node) = before.get(far) &&
            let Some(put) = after.iter().take(far + 1).position(|other| other == node)
        {
            return Some((far, put));
        }
        if let Some(node) = after.get(far) &&
            let Some(out) = before.iter().take(far + 1).position(|other| other == node)
        {
            return Some((out, far));
        }
    }
    let seen = |list: &[NodeId]| -> HashMap<NodeId, usize> {
        list.iter().copied().take(LOOK_AHEAD + 1).zip(0..).collect()
    };
    let (mut in_before, mut in_after) = (seen(before), seen(after));
    for far in LOOK_AHEAD + 1..end {
        if let Some(node) = before.get(far) {
            if let Some(put) = in_after.get(node) {
                return Some((far, *put));
            }
            in_before.insert(*node, far);
        }
        if let Some(node) = after.get(far) {
            if let Some(out) = in_before.get(node) {
                return Some((*out, far));
            }
            in_after.insert(*node, far);
        }
    }
    None
}

/// Puts into `dropped` what of the list `before` is not kept where it was, and hands to `added`
/// what of the list `after` is not one of the kept. What is kept is in both, in the same order;
/// a node that changes its place among them is in both of the others.
fn compare(
    before: &[NodeId],
    after: &[NodeId],
    dropped: &mut HashSet<NodeId>,
    mut added: impl FnMut(NodeId),
) {
    let (mut old, mut new) = (0, 0);
    while old < before.len() && new < after.len() {
        if before[old] == after[new] {
            old += 1;
            new += 1;
            continue;
        }
        // Some were taken out here, or put in, or are in place of others.
        let Some((out, put)) = next_match(&before[old..], &after[new..]) else {
            break;
        };
        dropped.extend(&before[old..old + out]);
        after[new..new + put].iter().copied().for_each(&mut added);
        old += out;
        new += put;
    }
    dropped.extend(&before[old..]);
    after[new..].iter().copied().for_each(added);
}

impl Gate {
    /// Whether a reader that holds what was noted can take `update`; if not, why not.
    pub fn check(&self, update: &TreeUpdate) -> Result<Fits, String> {
        let id = update.tree_id;
        let old = self.trees.get(&id);
        if self.trees.is_empty() && (id != TreeId::ROOT || update.tree.is_none()) {
            return Err("the first tree is not the window's own, whole".to_owned());
        }
        if id != TreeId::ROOT {
            if !self.grafted.contains_key(&id) {
                return Err(format!("no node holds the tree {id:?}"));
            }
            if old.is_none() && update.tree.is_none() {
                return Err(format!("the tree {id:?} is not there to be changed"));
            }
        }
        let change = self.change(update, old)?;

        // The trees whose graft node goes, and those that hang from them.
        let mut gone: Vec<TreeId> = change
            .freed
            .iter()
            .filter(|graft| !change.grafts.contains_key(graft))
            .copied()
            .collect();
        let mut at = 0;
        while at < gone.len() {
            if let Some(tree) = self.trees.get(&gone[at]) {
                gone.extend(tree.grafts.keys());
            }
            at += 1;
        }

        let fits = Fits { id, change, gone };
        self.check_focus(&fits)?;
        Ok(fits)
    }

    /// What `update` changes of the tree `old`, if what comes of it is still one tree.
    fn change(&self, update: &TreeUpdate, old: Option<&Subtree>) -> Result<Change, String> {
        let id = update.tree_id;
        let held = |node: &NodeId| old.and_then(|old| old.nodes.get(node));
        let parent_before = |node: &NodeId| held(node).and_then(|held| held.parent);
        let old_root = old.and_then(|old| old.root);
        let Some(root) = update.tree.as_ref().map(|tree| tree.root).or(old_root) else {
            return Err(format!("the tree {id:?} has no root"));
        };
        // The root stays, or goes to a node that is new to the tree. A node from further down
        // would keep its old parent in the library, or be dropped with what that parent lets go
        // of, and either can end the program (issue #2319).
        if old_root != Some(root) && held(&root).is_some() {
            return Err(format!(
                "the root of the tree {id:?} moves to {root:?}, which hung from another node"
            ));
        }

        let mut nodes = HashMap::with_capacity(update.nodes.len());
        let mut named = HashMap::new();
        let mut dropped = HashSet::new();
        for (node_id, node) in &update.nodes {
            let children = node.children();
            let before = held(node_id).map_or(&[][..], |held| &held.shape.children);
            let mut twice = None;
            compare(before, children, &mut dropped, |child| {
                if named.insert(child, *node_id).is_some() {
                    twice = Some(child);
                }
            });
            if let Some(child) = twice {
                return Err(format!("{child:?} of the tree {id:?} is named twice"));
            }
            let shape = Shape {
                children: children.to_vec(),
                graft: node.tree_id(),
            };
            // The library looks at each in turn, so the last word is not the only one.
            if nodes.insert(*node_id, shape).is_some() {
                return Err(format!("{node_id:?} of the tree {id:?} is there twice"));
            }
        }

        // What no node of the update lists any more, and none names anew, goes, with what hangs
        // from it.
        let mut waiting: Vec<NodeId> = dropped
            .iter()
            .copied()
            .chain(old_root)
            .filter(|node| *node != root && !named.contains_key(node))
            .collect();
        let mut removed = HashSet::new();
        while let Some(node_id) = waiting.pop() {
            if nodes.contains_key(&node_id) {
                return Err(format!("{node_id:?} of the tree {id:?} hangs from nothing"));
            }
            removed.insert(node_id);
            if let Some(held) = held(&node_id) {
                waiting.extend(
                    held.shape
                        .children
                        .iter()
                        .filter(|child| !named.contains_key(child)),
                );
            }
        }

        // Whether the parent that a node had, if it had one, lets go of it.
        let let_go = |node: &NodeId| {
            parent_before(node).is_none_or(|parent| {
                if nodes.contains_key(&parent) {
                    dropped.contains(node)
                } else {
                    removed.contains(&parent)
                }
            })
        };
        if !nodes.contains_key(&root) && held(&root).is_none() {
            return Err(format!("{root:?} of the tree {id:?} is not there"));
        }
        if named.contains_key(&root) {
            return Err(format!("{root:?} of the tree {id:?} has two parents"));
        }
        for child in named.keys() {
            if !nodes.contains_key(child) && held(child).is_none() {
                return Err(format!("{child:?} of the tree {id:?} is not there"));
            }
            if !let_go(child) {
                return Err(format!("{child:?} of the tree {id:?} has two parents"));
            }
        }
        if let Some(stray) = nodes.keys().find(|node| {
            **node != root && !named.contains_key(node) && parent_before(node).is_none()
        }) {
            return Err(format!("{stray:?} of the tree {id:?} hangs from nothing"));
        }

        // Each node has one parent now, so one that the root does not reach is in a ring, and a
        // ring has a new link. A ring with a node that was there before has one that moved: the
        // way up from it is followed. A ring of new nodes alone is found on its own.
        let parent_after = |node: &NodeId| named.get(node).copied().or_else(|| parent_before(node));
        let is_new = |node: &NodeId| held(node).is_none();
        // The walk that each node was last passed by.
        let mut hung = HashMap::new();
        let mut hung_new = HashMap::new();
        for (walk, (child, parent)) in named.iter().enumerate() {
            let new = is_new(child);
            if !new && parent_before(child) == Some(*parent) {
                continue;
            }
            let passed = if new { &mut hung_new } else { &mut hung };
            let mut at = Some(*child);
            while let Some(node_id) = at {
                if new && !is_new(&node_id) {
                    break;
                }
                match passed.entry(node_id) {
                    Entry::Occupied(before) if *before.get() == walk => {
                        return Err(format!("{node_id:?} of the tree {id:?} hangs from itself"));
                    },
                    // An earlier walk went this way, and found its end.
                    Entry::Occupied(_) => break,
                    Entry::Vacant(place) => {
                        place.insert(walk);
                    },
                }
                at = parent_after(&node_id);
            }
        }

        // The graft nodes of the update. The others are as they were.
        let mut grafts = HashMap::new();
        for (node_id, shape) in &nodes {
            let Some(graft) = shape.graft else {
                continue;
            };
            if !shape.children.is_empty() {
                return Err(format!("{node_id:?} holds a tree and has children"));
            }
            let held_by_another_node = old
                .and_then(|old| old.grafts.get(&graft))
                .is_some_and(|holder| !nodes.contains_key(holder) && !removed.contains(holder));
            if graft == TreeId::ROOT ||
                graft == id ||
                self.grafted.get(&graft).is_some_and(|holder| *holder != id) ||
                held_by_another_node ||
                grafts.insert(graft, *node_id).is_some()
            {
                return Err(format!("the tree {graft:?} cannot hang from {node_id:?}"));
            }
        }
        let freed = nodes
            .keys()
            .chain(&removed)
            .filter_map(|node| held(node)?.shape.graft)
            .collect();

        let focus = update.focus;
        if !nodes.contains_key(&focus) && (held(&focus).is_none() || removed.contains(&focus)) {
            return Err(format!("the focus {focus:?} is not in the tree {id:?}"));
        }
        Ok(Change {
            root,
            focus,
            nodes,
            named,
            removed,
            grafts,
            freed,
        })
    }

    /// The keyboard is followed from the window's tree through the graft nodes: each one that it
    /// reaches must have its tree.
    fn check_focus(&self, fits: &Fits) -> Result<(), String> {
        // Of the tree `id` as it will be: `None` if it is not there, else the tree that the
        // keyboard goes on to from it, if it is on a graft node.
        let after = |id: &TreeId| -> Option<Option<TreeId>> {
            let tree = self.trees.get(id);
            let held = |node: &NodeId| tree?.nodes.get(node)?.shape.graft;
            if *id == fits.id {
                let change = &fits.change;
                Some(match change.nodes.get(&change.focus) {
                    Some(shape) => shape.graft,
                    None => held(&change.focus),
                })
            } else if fits.gone.contains(id) {
                None
            } else {
                tree.map(|tree| tree.focus.as_ref().and_then(held))
            }
        };
        let mut tree = after(&TreeId::ROOT);
        // No more steps than there are trees.
        for _ in 0..=self.trees.len() {
            let Some(here) = tree else {
                break;
            };
            let Some(graft) = here else {
                return Ok(());
            };
            tree = after(&graft);
            if tree.is_none() {
                return Err(format!(
                    "the focus is on the node of the tree {graft:?}, which is not there"
                ));
            }
        }
        Err("the focus goes round in the trees".to_owned())
    }

    /// Notes an update that the reader has taken.
    pub fn note(&mut self, fits: Fits) {
        let Fits { id, change, gone } = fits;
        for gone in &gone {
            self.trees.remove(gone);
            self.grafted.remove(gone);
        }
        let tree = self.trees.entry(id).or_default();
        tree.root = Some(change.root);
        tree.focus = Some(change.focus);
        for graft in &change.freed {
            tree.grafts.remove(graft);
        }
        for (graft, node) in change.grafts {
            tree.grafts.insert(graft, node);
            self.grafted.insert(graft, id);
        }
        for node in &change.removed {
            tree.nodes.remove(node);
        }
        if tree.nodes.is_empty() {
            tree.nodes.reserve(change.nodes.len());
        }
        for (node, shape) in change.nodes {
            match tree.nodes.entry(node) {
                Entry::Occupied(held) => held.into_mut().shape = shape,
                Entry::Vacant(place) => {
                    place.insert(Held {
                        shape,
                        parent: None,
                    });
                },
            }
        }
        for (child, parent) in change.named {
            if let Some(held) = tree.nodes.get_mut(&child) {
                held.parent = Some(parent);
            }
        }
    }

    /// Whether `update` may be handed over, noting it if it may. One that may not is named in
    /// the log.
    pub fn admit(&mut self, update: &TreeUpdate) -> bool {
        match self.check(update) {
            Ok(fits) => {
                self.note(fits);
                true
            },
            Err(why) => {
                left_out(&why);
                false
            },
        }
    }
}

/// Names an update that was not handed over.
pub fn left_out(why: &str) {
    eprintln!("preck-shell: an update of the accessibility tree was left out: {why}");
}

#[cfg(test)]
mod tests;
