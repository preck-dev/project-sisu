// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The accessibility tree of the drop-down list of a `<select>` (`docs/design/ux/select.md`): a
//! list box, with the groups as groups and the options as options that say whether they are
//! chosen.

use super::*;
use crate::select::{List, Row};

/// The node of an option.
pub fn select_option_node(option: usize) -> NodeId {
    NodeId(SELECT_OPTION + option as u64)
}

/// The option that a node stands for, if it is one.
pub fn select_option_of(node: NodeId) -> Option<usize> {
    let number = node.0.checked_sub(SELECT_OPTION)?;
    (number < SELECT_SPAN).then_some(number as usize)
}

/// The open list.
pub(super) fn select_nodes(list: &List, layout: &Layout, nodes: &mut Vec<(NodeId, Node)>) {
    let mut children = Vec::new();
    let mut group: Option<(NodeId, Node, Vec<NodeId>)> = None;
    let mut groups = 0;
    let finish = |group: &mut Option<(NodeId, Node, Vec<NodeId>)>,
                  nodes: &mut Vec<(NodeId, Node)>| {
        if let Some((id, mut node, own)) = group.take() {
            node.set_children(own);
            nodes.push((id, node));
        }
    };
    for row in &list.rows {
        match row {
            Row::Heading(label) => {
                finish(&mut group, nodes);
                let id = NodeId(SELECT_GROUP + groups);
                let mut node = Node::new(Role::Group);
                node.set_label(label.clone());
                set_bounds(&mut node, layout, Part::SelectGroup(groups as usize));
                groups += 1;
                children.push(id);
                group = Some((id, node, Vec::new()));
            },
            Row::Option {
                index,
                label,
                enabled,
                grouped,
            } => {
                let mut node = Node::new(if list.menu {
                    Role::MenuItem
                } else {
                    Role::ListBoxOption
                });
                node.set_label(label.clone());
                if !list.menu {
                    node.set_selected(list.chosen.contains(index));
                }
                set_bounds(&mut node, layout, Part::SelectOption(*index));
                if *enabled {
                    node.add_action(Action::Click);
                    node.add_action(Action::Focus);
                } else {
                    node.set_disabled();
                }
                let id = select_option_node(*index);
                nodes.push((id, node));
                if !*grouped {
                    finish(&mut group, nodes);
                }
                match &mut group {
                    Some((_, _, own)) => own.push(id),
                    None => children.push(id),
                }
            },
        }
    }
    finish(&mut group, nodes);
    let mut node = if list.menu {
        let mut node = Node::new(Role::Menu);
        node.set_label(strings::page_menu::NAME);
        node
    } else {
        let mut node = Node::new(Role::ListBox);
        node.set_label(strings::SELECT_LIST);
        node
    };
    if list.multiple {
        node.set_multiselectable();
    }
    set_bounds(&mut node, layout, Part::SelectList);
    node.add_action(Action::Focus);
    node.set_children(children);
    nodes.push((SELECT, node));
}
