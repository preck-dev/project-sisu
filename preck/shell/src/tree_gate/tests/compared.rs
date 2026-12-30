// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The check that walks only what changes, against the one that walks the whole tree
//! (`whole.rs`): the same verdict on every update, and the same trees afterwards (issue #2304).
//! And what a small change of a long page costs.

use std::time::{Duration, Instant};

use super::*;

/// The picture of the gate, after a look at what the whole walk had no need of: that each node
/// knows its parent, and each tree its graft nodes.
fn picture(gate: &Gate) -> Picture {
    let trees = gate
        .trees
        .iter()
        .map(|(id, tree)| {
            let mut parents = BTreeMap::new();
            let mut grafts = BTreeMap::new();
            for (node_id, held) in &tree.nodes {
                for child in &held.shape.children {
                    parents.insert(child.0, *node_id);
                }
                if let Some(graft) = held.shape.graft {
                    grafts.insert(graft.0, *node_id);
                }
            }
            for (node_id, held) in &tree.nodes {
                assert_eq!(held.parent, parents.get(&node_id.0).copied(), "{node_id:?}");
            }
            let noted: BTreeMap<_, _> = tree.grafts.iter().map(|(a, b)| (a.0, *b)).collect();
            assert_eq!(noted, grafts);
            let nodes = tree
                .nodes
                .iter()
                .map(|(id, held)| (id.0, (held.shape.children.clone(), held.shape.graft)))
                .collect();
            let root = tree.root.expect("a root");
            let focus = tree.focus.expect("a focus");
            (id.0, (root, focus, nodes))
        })
        .collect();
    let grafted = gate.grafted.iter().map(|(a, b)| (a.0, b.0)).collect();
    (trees, grafted)
}

/// Both checks, side by side.
#[derive(Default)]
struct Both {
    new: Gate,
    old: whole::Gate,
    library: Library,
    taken: Vec<TreeUpdate>,
    refused: usize,
}

impl Both {
    fn hand_over(&mut self, update: TreeUpdate) -> bool {
        match (self.new.check(&update), self.old.check(&update)) {
            (Ok(new), Ok(old)) => {
                self.new.note(new);
                self.old.note(old);
                assert_eq!(
                    picture(&self.new),
                    self.old.picture(),
                    "after {update:#?}, which followed {:#?}",
                    self.taken
                );
                // The library is the judge of what may be taken, not the other check.
                let lives = catch_unwind(AssertUnwindSafe(|| self.library.take(&update)));
                assert!(
                    lives.is_ok(),
                    "the library ended on {update:#?}, which followed {:#?}",
                    self.taken
                );
                self.taken.push(update);
                true
            },
            (Err(_), Err(_)) => {
                self.refused += 1;
                false
            },
            (new, old) => panic!(
                "new: {:?}, old: {:?}, on {update:#?}, which followed {:#?}",
                new.err(),
                old.err(),
                self.taken
            ),
        }
    }
}

struct Random(u64);

impl Random {
    fn below(&mut self, below: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.0 >> 33) % below as u64) as usize
    }

    fn one_in(&mut self, of: usize) -> bool {
        self.below(of) == 0
    }
}

type Shapes = BTreeMap<u64, (Vec<NodeId>, Option<TreeId>)>;

/// `from` and everything below it.
fn below(nodes: &Shapes, from: u64) -> Vec<u64> {
    let mut found = vec![from];
    let mut at = 0;
    while at < found.len() {
        if let Some((children, _)) = nodes.get(&found[at]) {
            // An edit before this one can have made a ring.
            for child in children {
                if !found.contains(&child.0) {
                    found.push(child.0);
                }
            }
        }
        at += 1;
    }
    found
}

fn any_node(random: &mut Random, nodes: &Shapes) -> u64 {
    *nodes.keys().nth(random.below(nodes.len())).expect("a node")
}

/// One edit of a tree, as a page makes them: most leave it a tree, a few do not.
fn edit(random: &mut Random, nodes: &mut Shapes, root: &mut u64, next: &mut u64) {
    let at = any_node(random, nodes);
    match random.below(9) {
        // A few new nodes, side by side, one of them with a child.
        0 | 1 => {
            let how_many = 1 + if random.one_in(6) {
                random.below(20)
            } else {
                random.below(3)
            };
            let mut new = Vec::new();
            for _ in 0..how_many {
                *next += 1;
                nodes.insert(*next, (Vec::new(), None));
                new.push(NodeId(*next));
            }
            if random.one_in(3) {
                *next += 1;
                nodes.insert(*next, (Vec::new(), None));
                let first = nodes.get_mut(&new[0].0).expect("the new node");
                first.0.push(NodeId(*next));
            }
            let (children, _) = nodes.get_mut(&at).expect("a node");
            let place = random.below(children.len() + 1);
            children.splice(place..place, new);
        },
        // Some children are taken out, a few or many.
        2 => {
            let (children, _) = nodes.get_mut(&at).expect("a node");
            if !children.is_empty() {
                let from = random.below(children.len());
                let most = children.len() - from;
                let how_many = if random.one_in(5) {
                    1 + random.below(most)
                } else {
                    1 + random.below(most.min(3))
                };
                children.drain(from..from + how_many);
            }
        },
        // A node moves; now and then into what hangs from it, which makes a ring.
        3 => {
            let moved = any_node(random, nodes);
            let inside = below(nodes, moved);
            if inside.contains(&at) && !random.one_in(8) {
                return;
            }
            if !random.one_in(12) {
                for (children, _) in nodes.values_mut() {
                    children.retain(|child| child.0 != moved);
                }
            }
            let (children, _) = nodes.get_mut(&at).expect("a node");
            let place = random.below(children.len() + 1);
            children.insert(place, NodeId(moved));
        },
        // Children change their places.
        4 => {
            let (children, _) = nodes.get_mut(&at).expect("a node");
            if children.len() > 1 {
                if random.one_in(2) {
                    let a = random.below(children.len());
                    let b = random.below(children.len());
                    children.swap(a, b);
                } else {
                    let by = 1 + random.below(children.len() - 1);
                    children.rotate_left(by);
                }
            }
        },
        // Children go into a new node between them and their parent.
        5 => {
            *next += 1;
            let (children, _) = nodes.get_mut(&at).expect("a node");
            let from = random.below(children.len() + 1);
            let wrapped: Vec<NodeId> = children.splice(from.., [NodeId(*next)]).collect();
            nodes.insert(*next, (wrapped, None));
        },
        // Another root: a new node above the old one, or one of the tree.
        6 => {
            if random.one_in(2) {
                *next += 1;
                nodes.insert(*next, (vec![NodeId(*root)], None));
                *root = *next;
            } else {
                if !random.one_in(6) {
                    for (children, _) in nodes.values_mut() {
                        children.retain(|child| child.0 != at);
                    }
                }
                *root = at;
            }
        },
        // A node takes a tree, or lets go of it.
        7 => {
            let trees = [TreeId::ROOT, VIEW, DOCUMENT, OTHER];
            let (_, graft) = nodes.get_mut(&at).expect("a node");
            *graft = if graft.is_some() && !random.one_in(3) {
                None
            } else {
                Some(trees[random.below(4)])
            };
        },
        // Wrong on purpose: a child from anywhere, or one that is nowhere.
        _ => {
            if !random.one_in(4) {
                return;
            }
            let child = if random.one_in(2) {
                any_node(random, nodes)
            } else {
                *next + 100
            };
            let (children, _) = nodes.get_mut(&at).expect("a node");
            let place = random.below(children.len() + 1);
            children.insert(place, NodeId(child));
        },
    }
}

const OTHER: TreeId = TreeId(Uuid::from_bytes([3; 16]));

/// An update that makes of the tree `id` something near to what a few edits make of it.
fn some_change(random: &mut Random, both: &Both, id: TreeId, next: &mut u64) -> TreeUpdate {
    let (trees, _) = both.old.picture();
    let (old_root, old_focus, old) = match trees.get(&id.0) {
        Some((root, focus, nodes)) => (root.0, focus.0, nodes.clone()),
        None => {
            *next += 1;
            (*next, *next, Shapes::from([(*next, (Vec::new(), None))]))
        },
    };
    let mut nodes = old.clone();
    let mut root = old_root;
    for _ in 0..1 + random.below(4) {
        edit(random, &mut nodes, &mut root, next);
    }
    // As a page does it: what nothing holds is forgotten, and the changed nodes are sent.
    let mut kept = std::collections::BTreeSet::new();
    let mut waiting = vec![root];
    while let Some(node_id) = waiting.pop() {
        if kept.insert(node_id) &&
            let Some((children, _)) = nodes.get(&node_id)
        {
            waiting.extend(children.iter().map(|child| child.0));
        }
    }
    let new_tree = !trees.contains_key(&id.0);
    let mut sent: Vec<(u64, Node)> = nodes
        .iter()
        .filter(|(node_id, shape)| {
            kept.contains(node_id) && (new_tree || old.get(node_id) != Some(shape))
        })
        .map(|(node_id, (children, graft))| {
            let children: Vec<u64> = children.iter().map(|child| child.0).collect();
            (*node_id, node(&children, *graft))
        })
        .collect();
    // Some that did not change are sent too.
    for _ in 0..random.below(3) {
        let node_id = any_node(random, &old);
        if kept.contains(&node_id) && !sent.iter().any(|(sent, _)| *sent == node_id) {
            let (children, graft) = &nodes[&node_id];
            let children: Vec<u64> = children.iter().map(|child| child.0).collect();
            sent.push((node_id, node(&children, *graft)));
        }
    }
    // And now and then the update is not what it should be.
    if !sent.is_empty() && random.one_in(12) {
        let at = random.below(sent.len());
        if random.one_in(3) {
            let twice = sent[at].clone();
            sent.push(twice);
        } else {
            sent.remove(at);
        }
    }
    let mut focus = if kept.contains(&old_focus) && !random.one_in(4) {
        old_focus
    } else {
        *kept
            .iter()
            .nth(random.below(kept.len()))
            .expect("the root at least")
    };
    if random.one_in(20) {
        focus = any_node(random, &old);
    }
    let named_root = (new_tree || root != old_root || random.one_in(2)).then_some(root);
    update(id, named_root, sent, focus)
}

/// How many cases a random comparison runs: `PRECK_TREE_ROUNDS` times as many, for a long run by
/// hand.
fn rounds(cases: usize) -> usize {
    let times = std::env::var("PRECK_TREE_ROUNDS").ok();
    cases * times.map_or(1, |times| times.parse().expect("a number"))
}

#[test]
fn right_and_wrong_changes_get_the_same_verdict_from_both_checks() {
    let mut random = Random(0x2304);
    let trees = [TreeId::ROOT, VIEW, DOCUMENT, OTHER];
    let (mut taken, mut refused) = (0, 0);
    for _ in 0..rounds(600) {
        let mut both = Both::default();
        assert!(both.hand_over(window(false, 2)));
        assert!(both.hand_over(window(true, 2)));
        assert!(both.hand_over(view(0)));
        assert!(both.hand_over(document()));
        let mut next = 100;
        for _ in 0..80 {
            // The document is the one that changes most.
            let id = if random.one_in(2) {
                DOCUMENT
            } else {
                trees[random.below(4)]
            };
            let change = some_change(&mut random, &both, id, &mut next);
            both.hand_over(change);
        }
        taken += both.taken.len();
        refused += both.refused;
    }
    eprintln!("edited trees: {taken} taken, {refused} refused");
    assert!(taken > 15_000, "{taken}");
    assert!(refused > 10_000, "{refused}");
}

/// Updates of any shape, most of them wrong, on a handful of nodes, so that every way of
/// naming one twice, moving it and losing it comes up.
#[test]
fn updates_of_any_shape_get_the_same_verdict_from_both_checks() {
    let mut random = Random(0x2275);
    let trees = [TreeId::ROOT, VIEW, DOCUMENT];
    let mut taken = 0;
    for _ in 0..rounds(3000) {
        let mut both = Both::default();
        assert!(both.hand_over(window(false, 2)));
        for _ in 0..60 {
            let id = trees[random.below(3)];
            let mut nodes = Vec::new();
            for _ in 0..random.below(4) {
                let children: Vec<u64> = (0..random.below(3))
                    .map(|_| random.below(6) as u64)
                    .collect();
                let graft = random.one_in(4).then(|| trees[random.below(3)]);
                let at = random.below(6) as u64;
                nodes.push((at, node(&children, graft)));
            }
            let root = random.one_in(2).then(|| random.below(3) as u64);
            let next = update(id, root, nodes, random.below(6) as u64);
            taken += usize::from(both.hand_over(next));
        }
    }
    eprintln!("updates of any shape: {taken} taken");
    assert!(taken > 2_000, "{taken}");
}

/// Long lists of children, changed in many places at once: what [`compare`] looks ahead for.
#[test]
fn long_lists_of_children_get_the_same_verdict_from_both_checks() {
    let mut random = Random(0x9);
    let (mut taken, mut refused) = (0, 0);
    for _ in 0..rounds(3000) {
        // Few numbers, so that a child often comes back, or comes twice.
        let mut list: Vec<u64> = (10..50).collect();
        let mut both = Both::default();
        assert!(both.hand_over(window(false, 2)));
        for step in 0..6 {
            let mut new = list.clone();
            for _ in 0..1 + random.below(5) {
                let at = random.below(new.len() + 1);
                match random.below(4) {
                    0 => new.insert(at, 10 + random.below(60) as u64),
                    1 if at < new.len() => {
                        new.remove(at);
                    },
                    2 => {
                        let end = at + random.below(new.len() - at + 1);
                        new.drain(at..end);
                    },
                    _ if at < new.len() => {
                        let moved = new.remove(at);
                        new.insert(random.below(new.len() + 1), moved);
                    },
                    _ => {},
                }
            }
            let mut children = vec![2];
            children.extend(&new);
            let mut nodes = vec![(1, node(&children, None))];
            nodes.extend(
                new.iter()
                    .filter(|child| step == 0 || !list.contains(child))
                    .map(|child| (*child, node(&[], None))),
            );
            nodes.sort_by_key(|(id, _)| *id);
            nodes.dedup_by_key(|(id, _)| *id);
            if both.hand_over(update(TreeId::ROOT, None, nodes, 2)) {
                list = new;
                taken += 1;
            } else {
                refused += 1;
            }
        }
    }
    eprintln!("long lists: {taken} taken, {refused} refused");
    assert!(taken > 5_000, "{taken}");
    assert!(refused > 1_000, "{refused}");
}

/// The quickest of many times that `updates`, which undo each other, are checked and noted.
/// The quickest, so that a machine that is busy with other things does not fail the test.
fn quickest(gate: &mut Gate, updates: &[TreeUpdate]) -> Duration {
    (0..30)
        .map(|_| {
            let started = Instant::now();
            for update in updates {
                let fits = gate.check(update).expect("the update fits");
                gate.note(fits);
            }
            started.elapsed() / updates.len() as u32
        })
        .min()
        .expect("it ran")
}

fn whole_document(nodes: Vec<(u64, Node)>) -> Gate {
    let mut gate = Gate::default();
    assert!(gate.admit(&window(true, 2)));
    assert!(gate.admit(&view(0)));
    assert!(gate.admit(&update(DOCUMENT, Some(0), nodes, 0)));
    gate
}

/// A page of 100,000 nodes and more in 1,000 sections: each change of a few nodes is checked and
/// noted in under a millisecond, also in a build that is not optimised.
#[test]
fn a_small_change_of_a_very_long_page_costs_little() {
    let section = |at: u64| 1 + at * 101;
    let sections: Vec<u64> = (0..1000).map(section).collect();
    let paragraphs =
        |at: u64| -> Vec<u64> { (section(at) + 1..=section(at) + 100).collect::<Vec<_>>() };
    let mut nodes = vec![(0, node(&sections, None))];
    for at in 0..1000 {
        nodes.push((section(at), node(&paragraphs(at), None)));
        nodes.extend(paragraphs(at).into_iter().map(|id| (id, node(&[], None))));
    }
    assert!(nodes.len() > 100_000);
    let mut gate = whole_document(nodes);
    let change = |nodes| update(DOCUMENT, Some(0), nodes, 0);

    let one_node = change(vec![(section(500) + 50, node(&[], None))]);
    // A paragraph goes to the end of the section and another is new in its place; and back.
    let new = 200_000;
    let mut with_new = paragraphs(500);
    with_new[10] = new;
    with_new.push(section(500) + 11);
    let put_in = change(vec![
        (section(500), node(&with_new, None)),
        (new, node(&[], None)),
    ]);
    let taken_out = change(vec![(section(500), node(&paragraphs(500), None))]);
    // A section changes its place in the page, and a paragraph its section.
    let mut turned = sections.clone();
    turned.swap(3, 900);
    let mut fewer = paragraphs(7);
    let goes = fewer.remove(0);
    let mut more = paragraphs(8);
    more.push(goes);
    let moved = change(vec![
        (0, node(&turned, None)),
        (section(7), node(&fewer, None)),
        (section(8), node(&more, None)),
    ]);
    let moved_back = change(vec![
        (0, node(&sections, None)),
        (section(7), node(&paragraphs(7), None)),
        (section(8), node(&paragraphs(8), None)),
    ]);

    for (what, updates) in [
        ("one node", vec![one_node]),
        ("a node put in and taken out", vec![put_in, taken_out]),
        ("nodes moved", vec![moved, moved_back]),
    ] {
        let took = quickest(&mut gate, &updates);
        eprintln!("{what}: {took:?}");
        assert!(took < Duration::from_millis(1), "{what}: {took:?}");
    }
}

/// One node with 100,000 children: an update that lists them all, with a few others, is compared
/// with the list before and not taken in anew. The bound is wide, as the list itself is as long
/// as the page.
#[test]
fn a_small_change_of_a_very_long_list_costs_little() {
    let list: Vec<u64> = (1..=100_000).collect();
    let mut nodes = vec![(0, node(&list, None))];
    nodes.extend(list.iter().map(|id| (*id, node(&[], None))));
    let mut gate = whole_document(nodes);

    // The oldest goes and a new one comes, as in a list that is kept to a length; and back.
    let mut turned = list.clone();
    turned.remove(0);
    turned.push(200_000);
    let change = |list: &[u64], new: u64| {
        update(
            DOCUMENT,
            Some(0),
            vec![(0, node(list, None)), (new, node(&[], None))],
            0,
        )
    };
    let updates = [change(&turned, 200_000), change(&list, 1)];
    let took = quickest(&mut gate, &updates);
    eprintln!("a list of 100,000: {took:?}");
    assert!(took < Duration::from_millis(5), "{took:?}");
}

/// Many children in a row come before the rest of a long list, and go again, alone and with as
/// many others replaced at its end: the comparison finds its place again (issue #2304).
#[test]
fn a_block_at_the_front_of_a_very_long_list_costs_little() {
    let list: Vec<u64> = (1..=100_000).collect();
    let mut nodes = vec![(0, node(&list, None))];
    nodes.extend(list.iter().map(|id| (*id, node(&[], None))));
    let mut gate = whole_document(nodes);
    let leaves =
        |ids: &[u64]| -> Vec<(u64, Node)> { ids.iter().map(|id| (*id, node(&[], None))).collect() };

    for block in [20, 1000] {
        for at_end in [0, block] {
            let front: Vec<u64> = (200_000..).take(block).collect();
            let end: Vec<u64> = (300_000..).take(at_end).collect();
            let (kept, replaced) = list.split_at(list.len() - at_end);
            let changed = [&front, kept, &end].concat();
            let change = |list: &[u64], new: Vec<(u64, Node)>| {
                let mut nodes = vec![(0, node(list, None))];
                nodes.extend(new);
                update(DOCUMENT, Some(0), nodes, 0)
            };
            let updates = [
                change(&changed, leaves(&[&front[..], &end].concat())),
                change(&list, leaves(replaced)),
            ];
            let took = quickest(&mut gate, &updates);
            eprintln!("{block} at the front, {at_end} at the end: {took:?}");
            // The nodes of a block cost something each. With its place lost, the comparison
            // takes 200 ms in a build that is not optimised.
            let bound = Duration::from_millis(if block == 20 { 5 } else { 50 });
            assert!(took < bound, "{block} and {at_end}: {took:?}");
        }
    }
}
