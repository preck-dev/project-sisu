// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The accessibility tree of the menu of a tab (rule GR13 of `docs/design/ux/tab-groups.md`: the
//! menus are menus).

use super::*;
use crate::tab_menu::{Stop, TabMenu};

/// The node of an entry.
pub fn tab_menu_stop_node(stop: Stop) -> NodeId {
    NodeId(
        TAB_MENU_STOP +
            match stop {
                Stop::NewGroup => 0,
                Stop::Remove => 1,
                Stop::Close => 2,
                Stop::MoveToNew => 3,
                Stop::AddTo(group) => 10 + u64::from(group),
                Stop::MoveTo(window) => 10_000 + window,
            },
    )
}

/// The entry that a node stands for, if it is one.
pub fn tab_menu_stop_of(node: NodeId) -> Option<Stop> {
    match node.0.checked_sub(TAB_MENU_STOP)? {
        0 => Some(Stop::NewGroup),
        1 => Some(Stop::Remove),
        2 => Some(Stop::Close),
        3 => Some(Stop::MoveToNew),
        number @ 10..10_000 => GroupId::try_from(number - 10).ok().map(Stop::AddTo),
        number @ 10_000..20_000 => Some(Stop::MoveTo(number - 10_000)),
        _ => None,
    }
}

/// The open menu: a menu item for each entry.
pub(super) fn tab_menu_nodes(menu: &TabMenu, layout: &Layout, nodes: &mut Vec<(NodeId, Node)>) {
    let mut children = Vec::new();
    for item in menu.items() {
        let mut node = Node::new(Role::MenuItem);
        node.set_label(item.label.clone());
        set_bounds(&mut node, layout, Part::TabMenuStop(item.stop));
        node.add_action(Action::Click);
        node.add_action(Action::Focus);
        let id = tab_menu_stop_node(item.stop);
        children.push(id);
        nodes.push((id, node));
    }
    let mut node = Node::new(Role::Menu);
    node.set_label(strings::TAB_MENU);
    set_bounds(&mut node, layout, Part::TabMenu);
    node.add_action(Action::Focus);
    node.set_children(children);
    nodes.push((TAB_MENU, node));
}
