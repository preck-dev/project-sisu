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
//! It keeps of a node only its children and the tree that is grafted onto it, and nothing that a
//! page says, so what it says of a refused update can go into the log.

use std::collections::{HashMap, HashSet};

use accesskit::{NodeId, TreeId, TreeUpdate};

#[derive(Clone, Default)]
struct Shape {
    children: Vec<NodeId>,
    graft: Option<TreeId>,
}

struct Subtree {
    root: NodeId,
    focus: NodeId,
    nodes: HashMap<NodeId, Shape>,
}

/// An update that fits, to be noted with [`Gate::note`] once the reader has taken it.
pub struct Fits {
    id: TreeId,
    subtree: Subtree,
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
        let Some(root) = update
            .tree
            .as_ref()
            .map(|tree| tree.root)
            .or_else(|| old.map(|old| old.root))
        else {
            return Err(format!("the tree {id:?} has no root"));
        };

        let mut changed = HashMap::new();
        let mut named = HashSet::new();
        for (node_id, node) in &update.nodes {
            for child in node.children() {
                if !named.insert(*child) {
                    return Err(format!("{child:?} of the tree {id:?} is named twice"));
                }
            }
            let shape = Shape {
                children: node.children().to_vec(),
                graft: node.tree_id(),
            };
            // The library looks at each in turn, so the last word is not the only one.
            if changed.insert(*node_id, shape).is_some() {
                return Err(format!("{node_id:?} of the tree {id:?} is there twice"));
            }
        }

        // The tree as it will be: what hangs from the root, with the changed nodes in place.
        let mut nodes = HashMap::new();
        let mut grafts = HashSet::new();
        let mut waiting = vec![root];
        while let Some(node_id) = waiting.pop() {
            let Some(shape) = changed
                .get(&node_id)
                .or_else(|| old.and_then(|old| old.nodes.get(&node_id)))
            else {
                return Err(format!("{node_id:?} of the tree {id:?} is not there"));
            };
            if let Some(graft) = shape.graft {
                if !shape.children.is_empty() {
                    return Err(format!("{node_id:?} holds a tree and has children"));
                }
                if graft == TreeId::ROOT ||
                    graft == id ||
                    self.grafted.get(&graft).is_some_and(|holder| *holder != id) ||
                    !grafts.insert(graft)
                {
                    return Err(format!("the tree {graft:?} cannot hang from {node_id:?}"));
                }
            }
            waiting.extend_from_slice(&shape.children);
            if nodes.insert(node_id, shape.clone()).is_some() {
                return Err(format!("{node_id:?} of the tree {id:?} has two parents"));
            }
        }
        if let Some(stray) = changed.keys().find(|node| !nodes.contains_key(node)) {
            return Err(format!("{stray:?} of the tree {id:?} hangs from nothing"));
        }
        if !nodes.contains_key(&update.focus) {
            return Err(format!(
                "the focus {:?} is not in the tree {id:?}",
                update.focus
            ));
        }

        // The trees whose graft node goes, and those that hang from them.
        let mut gone: Vec<TreeId> = old
            .into_iter()
            .flat_map(|old| old.nodes.values())
            .filter_map(|shape| shape.graft)
            .filter(|graft| !grafts.contains(graft))
            .collect();
        let mut at = 0;
        while at < gone.len() {
            if let Some(tree) = self.trees.get(&gone[at]) {
                gone.extend(tree.nodes.values().filter_map(|shape| shape.graft));
            }
            at += 1;
        }

        let fits = Fits {
            id,
            subtree: Subtree {
                root,
                focus: update.focus,
                nodes,
            },
            gone,
        };
        self.check_focus(&fits)?;
        Ok(fits)
    }

    /// The keyboard is followed from the window's tree through the graft nodes: each one that it
    /// reaches must have its tree.
    fn check_focus(&self, fits: &Fits) -> Result<(), String> {
        let after = |id: &TreeId| {
            if *id == fits.id {
                Some(&fits.subtree)
            } else if fits.gone.contains(id) {
                None
            } else {
                self.trees.get(id)
            }
        };
        let mut tree = after(&TreeId::ROOT);
        // No more steps than there are trees.
        for _ in 0..=self.trees.len() {
            let Some(here) = tree else {
                break;
            };
            let Some(graft) = here.nodes.get(&here.focus).and_then(|shape| shape.graft) else {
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
        for gone in &fits.gone {
            self.trees.remove(gone);
            self.grafted.remove(gone);
        }
        for shape in fits.subtree.nodes.values() {
            if let Some(graft) = shape.graft {
                self.grafted.insert(graft, fits.id);
            }
        }
        self.trees.insert(fits.id, fits.subtree);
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
