// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The accessibility tree of the line under the toolbar and of the pages of the window's own
//! that tell of a failure.

use super::*;

/// The node of the button of the line with this number.
pub fn line_button_node(index: usize) -> NodeId {
    NodeId(LINE_BUTTON + index as u64)
}

/// The node of the button of the page of ours with this number.
pub fn ours_button_node(index: usize) -> NodeId {
    NodeId(OURS_BUTTON + index as u64)
}

/// The number of the button of the line that a node stands for, if it is one.
pub fn line_button_of(node: NodeId) -> Option<usize> {
    let index = node.0.checked_sub(LINE_BUTTON)?;
    (index < OURS_BUTTON - LINE_BUTTON)
        .then(|| usize::try_from(index).ok())
        .flatten()
}

/// The number of the button of the page of ours that a node stands for, if it is one.
pub fn ours_button_of(node: NodeId) -> Option<usize> {
    let index = node.0.checked_sub(OURS_BUTTON)?;
    (index < OURS_TEXT - OURS_BUTTON)
        .then(|| usize::try_from(index).ok())
        .flatten()
}

/// The nodes of the line under the toolbar and of the page of ours, when the window shows them
/// (rules NA1 to NA3 and NA5 of `docs/design/ux/broken-site.md`).
///
/// The line is a status, a polite live region: a screen reader says its sentence when it
/// appears, and the keyboard does not move. Its buttons are named by their words, and "Close" by
/// the longer name that says what it closes. The page of ours is a document named by its
/// heading, whose description is its sentences; its sentences are also text inside it, so that
/// a person who reads the page rather than tabbing through it finds them, and its buttons are
/// buttons. "Details" and "More" say whether they are open.
pub(super) fn notice_nodes(state: &State, layout: &Layout, nodes: &mut Vec<(NodeId, Node)>) {
    if let Some(row) = &state.line {
        let mut line = Node::new(Role::Status);
        line.set_label(strings::LINE_REGION);
        line.set_live(Live::Polite);
        set_bounds(&mut line, layout, Part::Line);
        let mut children = vec![LINE_TEXT];
        let mut text = Node::new(Role::Label);
        text.set_value(row.sentence.clone());
        set_bounds(&mut text, layout, Part::Line);
        nodes.push((LINE_TEXT, text));
        for (index, button) in row.buttons.iter().enumerate() {
            let id = line_button_node(index);
            let mut node = Node::new(Role::Button);
            node.set_label(button.name());
            node.add_action(Action::Click);
            node.add_action(Action::Focus);
            set_bounds(&mut node, layout, Part::LineButton(index));
            nodes.push((id, node));
            children.push(id);
        }
        if let Some(copied) = row.status() {
            let mut node = Node::new(Role::Label);
            node.set_value(copied);
            set_bounds(&mut node, layout, Part::Line);
            nodes.push((LINE_COPIED, node));
            children.push(LINE_COPIED);
        }
        line.set_children(children);
        nodes.push((LINE, line));
    }

    if let Some(screen) = &state.ours {
        let mut document = Node::new(Role::Document);
        document.set_label(screen.heading.clone());
        document.set_description(screen.description());
        // The page of a lost process comes by itself, and the tab's name does not change with it:
        // a live region has a screen reader say its heading.
        if screen.is_crash() {
            document.set_live(Live::Polite);
        }
        set_bounds(&mut document, layout, Part::Ours);
        let mut children = Vec::new();
        let mut text_id = OURS_TEXT;
        let mut text = |nodes: &mut Vec<(NodeId, Node)>, words: &str| -> NodeId {
            let id = NodeId(text_id);
            text_id += 1;
            let mut node = Node::new(Role::Label);
            node.set_value(words);
            set_bounds(&mut node, layout, Part::Ours);
            nodes.push((id, node));
            id
        };
        for sentence in &screen.sentences {
            children.push(text(nodes, sentence));
        }
        for (index, action) in screen.buttons.iter().enumerate() {
            let id = ours_button_node(index);
            // The field is told without what is in it.
            let role = if *action == crate::notice::Action::PasswordField {
                Role::PasswordInput
            } else {
                Role::Button
            };
            let mut node = Node::new(role);
            node.set_label(action.words());
            node.add_action(Action::Click);
            node.add_action(Action::Focus);
            if action.is_toggle() {
                node.set_expanded(screen.open);
                node.add_action(Action::Expand);
                node.add_action(Action::Collapse);
                if let Some(description) = screen.toggle_description() {
                    node.set_description(description);
                }
            }
            set_bounds(&mut node, layout, Part::OursButton(index));
            nodes.push((id, node));
            children.push(id);
        }
        for words in &screen.under {
            children.push(text(nodes, words));
        }
        document.set_children(children);
        nodes.push((OURS, document));
    }
}
