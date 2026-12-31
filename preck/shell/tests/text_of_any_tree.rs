// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Reading the text of an accessibility tree never ends the program, whatever the tree says
//! (issue #2458). The reader is AccessKit's `accesskit_consumer`, with our changes
//! (`third_party/accesskit_consumer/PRECK.md`), which every system's adapter is built on.

use accesskit::{
    Node, NodeId, Point, Role, TextDirection, TextPosition, TextSelection, TreeId, TreeInfo,
    TreeUpdate,
};
use accesskit_consumer::{NodeRef, TextPosition as Position, Tree};

const ROOT: NodeId = NodeId(0);
const FIELD: NodeId = NodeId(1);
const FIRST_RUN: u64 = 10;

fn run(value: &str) -> Node {
    let mut run = Node::new(Role::TextRun);
    run.set_value(value);
    run.set_character_lengths(
        value
            .chars()
            .map(|c| c.len_utf8() as u8)
            .collect::<Vec<_>>(),
    );
    run
}

/// A window with one element that offers the text of `runs`.
fn update(role: Role, runs: Vec<Node>, selection: Option<TextSelection>) -> TreeUpdate {
    let mut root = Node::new(Role::Window);
    root.set_children(vec![FIELD]);
    let mut field = Node::new(role);
    let ids: Vec<NodeId> = (0..runs.len() as u64)
        .map(|index| NodeId(FIRST_RUN + index))
        .collect();
    field.set_children(ids.clone());
    if let Some(selection) = selection {
        field.set_text_selection(selection);
    }
    let mut nodes = vec![(ROOT, root), (FIELD, field)];
    nodes.extend(ids.into_iter().zip(runs));
    TreeUpdate {
        nodes,
        tree: Some(TreeInfo::new(ROOT)),
        tree_id: TreeId::ROOT,
        focus: ROOT,
    }
}

fn field(tree: &Tree) -> NodeRef<'_> {
    tree.state().root().children().next().expect("the element")
}

/// Asks everything a screen reader may ask of one place in the text.
fn ask(position: Position<'_>) {
    let steps = [
        position.forward_to_character_start(),
        position.forward_to_character_end(),
        position.backward_to_character_start(),
        position.forward_to_format_start(),
        position.forward_to_format_end(),
        position.backward_to_format_start(),
        position.forward_to_word_start(),
        position.forward_to_word_end(),
        position.backward_to_word_start(),
        position.forward_to_line_start(),
        position.forward_to_line_end(),
        position.backward_to_line_start(),
        position.forward_to_paragraph_start(),
        position.forward_to_paragraph_end(),
        position.backward_to_paragraph_start(),
    ];
    for other in steps {
        let mut range = position.to_degenerate_range();
        range.set_end(other);
        range.text();
        range.bounding_boxes();
        range.language();
        other.to_global_usv_index();
        other.to_global_utf16_index();
        other.to_line_index();
        other.is_word_start();
        other.is_format_start();
        other.is_paragraph_separator();
    }
}

/// Reads all of the element's text in every way there is.
fn read(node: NodeRef<'_>) {
    node.value();
    node.label();
    if let Some(selection) = node.text_selection() {
        selection.text();
    }
    node.text_selection_anchor();
    node.text_selection_focus();
    if !node.supports_text_ranges() {
        return;
    }
    let all = node.document_range();
    all.text();
    all.bounding_boxes();
    for index in 0..20 {
        node.line_range_from_index(index);
        node.text_position_from_global_usv_index(index);
        node.text_position_from_global_utf16_index(index);
    }
    node.text_position_at_point(Point::new(3.0, 3.0));
    let mut position = node.document_start();
    for _ in 0..40 {
        ask(position);
        position = position.forward_to_character_end();
    }
    let mut position = node.document_end();
    for _ in 0..40 {
        ask(position);
        position = position.backward_to_character_start();
    }
}

#[test]
fn a_text_run_without_a_value_is_read_as_empty() {
    let empty = Node::new(Role::TextRun);
    let tree = Tree::new(
        update(Role::TextInput, vec![empty, run("words")], None),
        false,
    );
    assert_eq!(field(&tree).document_range().text(), "words");
    assert_eq!(field(&tree).value().as_deref(), Some("words"));
    read(field(&tree));
}

#[test]
fn empty_runs_are_passed_over() {
    for runs in [
        vec![run("")],
        vec![run(""), run(""), run("")],
        vec![run("ab"), run(""), run(""), run("cd"), run(""), run("")],
        vec![run(""), run(""), run("ab\n"), run(""), run("")],
    ] {
        let text: String = runs.iter().filter_map(|run| run.value()).collect();
        let tree = Tree::new(update(Role::TextInput, runs, None), false);
        assert_eq!(field(&tree).document_range().text(), text);
        // One step for each character leads from one end of the text to the other.
        let mut forward = field(&tree).document_start();
        let mut backward = field(&tree).document_end();
        for _ in text.chars() {
            forward = forward.forward_to_character_end();
            backward = backward.backward_to_character_start();
        }
        assert!(forward.is_document_end());
        assert!(backward.is_document_start());
        read(field(&tree));
    }
}

#[test]
fn lists_that_do_not_fit_the_text_of_a_run_are_not_believed() {
    let lengths: [&[u8]; 5] = [&[], &[1], &[1, 1, 1, 1, 1, 1, 1, 1], &[3, 3], &[200, 200]];
    // One of the two lists for drawing is too short, the other fits.
    for (lengths, positions, widths) in lengths
        .into_iter()
        .flat_map(|lengths| [(lengths, 1, 5), (lengths, 5, 1)])
    {
        let mut wrong = run("é and");
        wrong.set_character_lengths(lengths.to_vec());
        wrong.set_character_positions(vec![0.0; positions]);
        wrong.set_character_widths(vec![5.0; widths]);
        wrong.set_word_starts(vec![4, 200, 0]);
        wrong.set_bounds(accesskit::Rect::new(0.0, 0.0, 100.0, 10.0));
        wrong.set_text_direction(TextDirection::LeftToRight);
        let tree = Tree::new(update(Role::TextInput, vec![wrong], None), false);
        assert_eq!(field(&tree).document_range().text(), "é and");
        read(field(&tree));
    }
}

#[test]
fn a_line_link_that_leads_nowhere_back_or_round_ends_the_line() {
    // To a node that is not there, to the element itself, to the run itself, and the wrong way.
    for target in [999, FIELD.0, FIRST_RUN, FIRST_RUN + 1, FIRST_RUN + 2] {
        for link_of in 0..3 {
            let mut runs = vec![run("one "), run("two "), run("three")];
            runs[link_of].set_previous_on_line(NodeId(target));
            runs[link_of].set_next_on_line(NodeId(target));
            let tree = Tree::new(update(Role::TextInput, runs, None), false);
            read(field(&tree));
        }
    }
}

/// The id of a second element beside the first, and of the one text run in it.
const OTHER: NodeId = NodeId(2);
const OTHER_RUN: NodeId = NodeId(20);

/// As [`update`], with a second element beside the first.
fn with_another(runs: Vec<Node>, selection: Option<TextSelection>) -> TreeUpdate {
    let mut two = update(Role::TextInput, runs, selection);
    two.nodes[0].1.set_children(vec![FIELD, OTHER]);
    let mut other = Node::new(Role::TextInput);
    other.set_children(vec![OTHER_RUN]);
    two.nodes.push((OTHER, other));
    two.nodes.push((OTHER_RUN, run("elsewhere")));
    two
}

#[test]
fn a_line_link_into_another_element_ends_the_line() {
    // Forward, out of the first element.
    let mut runs = vec![run("one "), run("two")];
    runs[1].set_next_on_line(OTHER_RUN);
    let tree = Tree::new(with_another(runs, None), false);
    let end = field(&tree).document_end();
    assert!(end.is_line_end());
    assert!(end.forward_to_line_end() == end);
    read(field(&tree));

    // Back, out of the second one.
    let mut two = with_another(vec![run("one "), run("two")], None);
    two.nodes
        .iter_mut()
        .find(|(id, _)| *id == OTHER_RUN)
        .unwrap()
        .1
        .set_previous_on_line(NodeId(FIRST_RUN));
    let tree = Tree::new(two, false);
    let other = || tree.state().root().children().nth(1).unwrap();
    let start = other().document_start();
    assert!(start.is_line_start());
    assert!(other().document_end().backward_to_line_start() == start);
    read(other());
}

#[test]
fn a_label_or_a_controlled_node_that_is_not_there_is_passed_over() {
    let gone = NodeId(999);
    let mut two = update(Role::Button, vec![], None);
    two.nodes[0].1.set_children(vec![FIELD, OTHER]);
    two.nodes[1].1.set_labelled_by(vec![gone, OTHER, gone]);
    two.nodes[1].1.set_controls(vec![gone, OTHER, gone]);
    let mut label = Node::new(Role::Label);
    label.set_value("words");
    two.nodes.push((OTHER, label));
    let tree = Tree::new(two, false);
    let button = field(&tree);
    assert_eq!(button.labelled_by().size_hint().0, 0);
    assert_eq!(button.labelled_by().count(), 1);
    assert_eq!(button.labelled_by().rev().count(), 1);
    assert_eq!(button.controls().count(), 1);
    assert_eq!(button.controls().rev().count(), 1);
    assert_eq!(button.label().as_deref(), Some("words"));
}

#[test]
fn a_selection_in_no_text_run_of_the_element_is_no_selection() {
    for target in [NodeId(999), ROOT, FIELD, OTHER_RUN] {
        let position = TextPosition {
            node: target,
            character_index: 1,
        };
        let selection = TextSelection {
            anchor: position,
            focus: position,
        };
        let tree = Tree::new(with_another(vec![run("words")], Some(selection)), false);
        assert!(field(&tree).text_selection().is_none());
        read(field(&tree));
    }
}

#[test]
fn a_kept_range_whose_text_has_left_the_element_is_gone() {
    let mut tree = Tree::new(with_another(vec![run("abc"), run("def")], None), false);
    let kept = field(&tree).document_range().downgrade();
    assert!(kept.upgrade(tree.state()).is_some());
    // The second run moves to the other element.
    let mut moved = with_another(vec![run("abc"), run("def")], None);
    moved.nodes[1].1.set_children(vec![NodeId(FIRST_RUN)]);
    moved
        .nodes
        .iter_mut()
        .find(|(id, _)| *id == OTHER)
        .unwrap()
        .1
        .set_children(vec![OTHER_RUN, NodeId(FIRST_RUN + 1)]);
    tree.update_and_process_changes(moved, &mut NoChanges);
    assert!(kept.upgrade(tree.state()).is_none());
}

struct NoChanges;

impl accesskit_consumer::TreeChangeHandler for NoChanges {
    fn node_added(&mut self, _: &NodeRef) {}
    fn node_updated(&mut self, _: &NodeRef, _: &NodeRef) {}
    fn focus_moved(&mut self, _: Option<&NodeRef>, _: Option<&NodeRef>) {}
    fn node_removed(&mut self, _: &NodeRef) {}
}
