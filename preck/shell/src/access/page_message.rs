// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The accessibility tree of a page's `alert`, `confirm` and `prompt`
//! (`docs/design/ux/page-messages.md`): a dialog named by the site and described by the message,
//! with its field, its check box and its buttons.

use super::*;
use crate::page_message::{Kind, Shown, Stop};

/// The node of a control of the box.
pub fn page_message_node(stop: Stop) -> NodeId {
    match stop {
        Stop::Field => MESSAGE_FIELD,
        Stop::Tick => MESSAGE_TICK,
        Stop::Cancel => MESSAGE_CANCEL,
        Stop::Accept => MESSAGE_ACCEPT,
    }
}

/// The control that a node stands for, if it is one of the box's.
pub fn page_message_stop_of(node: NodeId) -> Option<Stop> {
    [Stop::Field, Stop::Tick, Stop::Cancel, Stop::Accept]
        .into_iter()
        .find(|stop| page_message_node(*stop) == node)
}

pub(super) fn page_message_nodes(shown: &Shown, layout: &Layout, nodes: &mut Vec<(NodeId, Node)>) {
    let mut children = vec![MESSAGE_TEXT];
    let mut words = Node::new(Role::Label);
    words.set_value(shown.text.clone());
    nodes.push((MESSAGE_TEXT, words));
    for stop in shown.stops() {
        let mut node = match stop {
            Stop::Field => {
                let mut node = Node::new(Role::TextInput);
                node.set_label(strings::MESSAGE_FIELD);
                node.set_value(shown.value.clone());
                node.add_action(Action::SetValue);
                node
            },
            Stop::Tick => {
                let mut node = Node::new(Role::CheckBox);
                node.set_label(strings::MESSAGE_STOP);
                node.set_toggled(shown.ticked.into());
                node.add_action(Action::Click);
                node
            },
            Stop::Cancel | Stop::Accept => {
                let mut node = Node::new(Role::Button);
                node.set_label(if stop == Stop::Accept {
                    strings::MESSAGE_OK
                } else {
                    strings::MESSAGE_CANCEL
                });
                node.add_action(Action::Click);
                node
            },
        };
        node.add_action(Action::Focus);
        set_bounds(&mut node, layout, Part::PageMessageStop(stop));
        let id = page_message_node(stop);
        children.push(id);
        nodes.push((id, node));
    }
    let mut dialog = Node::new(if shown.kind == Kind::Alert {
        Role::AlertDialog
    } else {
        Role::Dialog
    });
    dialog.set_label(shown.heading.clone());
    dialog.set_description(shown.text.clone());
    set_bounds(&mut dialog, layout, Part::PageMessage);
    dialog.set_children(children);
    nodes.push((MESSAGE, dialog));
}
