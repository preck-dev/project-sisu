// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The accessibility tree of the panel of the site button.

use super::*;

/// The node of a control of the panel.
pub fn control_node(control: Control) -> NodeId {
    NodeId(match control {
        Control::Switch => PANEL_CONTROL,
        Control::Show => PANEL_CONTROL + 1,
        Control::Reload => PANEL_CONTROL + 2,
        Control::StepOne => PANEL_CONTROL + 3,
        Control::StepTwo => PANEL_CONTROL + 7,
        Control::Back => PANEL_CONTROL + 4,
        Control::CopyList => PANEL_CONTROL + 5,
        Control::UpdateList => PANEL_CONTROL + 6,
        Control::Site(index) => PANEL_SITE + index as u64,
        // The rows of what the site may do (rules PL3 and PL4), one pair for each kind.
        Control::Remove(kind) => PANEL_CONTROL + 10 + kind_number(kind),
        Control::Ask(kind) => PANEL_CONTROL + 20 + kind_number(kind),
        Control::ChoosePlace => PANEL_CONTROL + 8,
        Control::OpenSystemSettings => PANEL_CONTROL + 9,
        Control::Embedded => PANEL_CONTROL + 31,
        Control::NewTabs => PANEL_CONTROL + 32,
        Control::Settings => PANEL_CONTROL + 30,
        Control::ClearData => PANEL_CONTROL + 33,
        Control::ClearCancel => PANEL_CONTROL + 34,
        Control::ClearConfirm => PANEL_CONTROL + 35,
    })
}

/// The place of a kind in the order of the panel's rows.
fn kind_number(kind: crate::permission::Kind) -> u64 {
    crate::permission::Kind::ALL
        .iter()
        .position(|candidate| *candidate == kind)
        .unwrap_or(0) as u64
}

/// The kind with this place, if there is one.
fn kind_at(number: u64) -> Option<crate::permission::Kind> {
    crate::permission::Kind::ALL
        .get(usize::try_from(number).ok()?)
        .copied()
}

/// The control of the panel that a node stands for, if it is one.
pub fn control_of(node: NodeId) -> Option<Control> {
    let id = node.0;
    if (PANEL_SITE..PANEL_OTHER).contains(&id) {
        return Some(Control::Site(usize::try_from(id - PANEL_SITE).ok()?));
    }
    match id.checked_sub(PANEL_CONTROL)? {
        0 => Some(Control::Switch),
        1 => Some(Control::Show),
        2 => Some(Control::Reload),
        3 => Some(Control::StepOne),
        7 => Some(Control::StepTwo),
        8 => Some(Control::ChoosePlace),
        9 => Some(Control::OpenSystemSettings),
        30 => Some(Control::Settings),
        31 => Some(Control::Embedded),
        32 => Some(Control::NewTabs),
        33 => Some(Control::ClearData),
        34 => Some(Control::ClearCancel),
        35 => Some(Control::ClearConfirm),
        4 => Some(Control::Back),
        5 => Some(Control::CopyList),
        6 => Some(Control::UpdateList),
        number @ 10..=19 => kind_at(number - 10).map(Control::Remove),
        number @ 20..=29 => kind_at(number - 20).map(Control::Ask),
        _ => None,
    }
}

/// The nodes of the panel of the site button (rules SA4, SA5, SA8 and SA9): a dialog named "Site
/// information", whose description is the first line about the connection and the sentence about
/// blocking; the heading, which has the keyboard when the panel opens; and a group for each
/// section, named as the specification names them. The rows are made from the same data the
/// window draws them from, so that what is drawn and what is said cannot differ.
pub(super) fn panel_nodes(panel: &Panel, layout: &Layout, nodes: &mut Vec<(NodeId, Node)>) {
    let mut next = PANEL_OTHER;
    let mut fresh = || {
        next += 1;
        NodeId(next)
    };

    let mut dialog = Node::new(Role::Dialog);
    dialog.set_label(strings::BUTTON_NAME);
    dialog.set_description(panel.description.clone());
    set_bounds(&mut dialog, layout, Part::Panel);
    let mut children = vec![PANEL_HEADING];

    // Rule SK1: the heading is where the keyboard is when the panel opens, and where a screen
    // reader should start reading. It is not a control, and it can take the keyboard.
    let mut heading = Node::new(Role::Heading);
    heading.set_label(panel.heading.clone());
    heading.set_level(1);
    heading.add_action(Action::Focus);
    set_bounds(&mut heading, layout, Part::PanelHeading);
    nodes.push((PANEL_HEADING, heading));
    for line in &panel.under_heading {
        let id = fresh();
        let mut text = Node::new(Role::Label);
        text.set_value(line.clone());
        set_bounds(&mut text, layout, Part::Panel);
        nodes.push((id, text));
        children.push(id);
    }

    for section in &panel.sections {
        let group_id = fresh();
        // Rule SA9: the list behind "Show" is a list; every other section is a group.
        let mut group = Node::new(match panel.view {
            View::List => Role::List,
            View::Main | View::Clear => Role::Group,
        });
        group.set_label(section.name.clone());
        if let Some(description) = &section.description {
            group.set_description(description.clone());
        }
        set_bounds(&mut group, layout, Part::Panel);
        let mut rows = Vec::new();
        for row in &section.rows {
            let (id, node) = match row {
                Row::Text(text) => {
                    let mut node = Node::new(Role::Label);
                    node.set_value(text.clone());
                    set_bounds(&mut node, layout, Part::Panel);
                    (fresh(), node)
                },
                Row::Title(title) => {
                    let mut node = Node::new(Role::Heading);
                    node.set_label(title.clone());
                    node.set_level(2);
                    set_bounds(&mut node, layout, Part::Panel);
                    (fresh(), node)
                },
                Row::Switch {
                    label,
                    on,
                    description,
                } => {
                    // Rule SA8: the switch has its own type, the name never changes, and its
                    // state is on or off. The words drawn in it are its state, not its name.
                    let mut node = Node::new(Role::Switch);
                    node.set_label(*label);
                    node.set_description(description.clone());
                    node.set_toggled(Toggled::from(*on));
                    node.add_action(Action::Click);
                    node.add_action(Action::Focus);
                    set_bounds(&mut node, layout, Part::PanelControl(Control::Switch));
                    (control_node(Control::Switch), node)
                },
                Row::Button {
                    control,
                    name,
                    description,
                    expanded,
                    ..
                } => {
                    let mut node = Node::new(Role::Button);
                    node.set_label(name.clone());
                    if let Some(description) = description {
                        node.set_description(description.clone());
                    }
                    if let Some(expanded) = expanded {
                        node.set_expanded(*expanded);
                        node.add_action(Action::Expand);
                        node.add_action(Action::Collapse);
                    }
                    node.add_action(Action::Click);
                    node.add_action(Action::Focus);
                    set_bounds(&mut node, layout, Part::PanelControl(*control));
                    (control_node(*control), node)
                },
                Row::Address {
                    kind,
                    address,
                    times,
                } => {
                    let mut node = Node::new(Role::ListItem);
                    let mut name = format!("{kind}, {address}");
                    if let Some(times) = times {
                        name.push_str(&format!(", {times}"));
                    }
                    node.set_label(name);
                    set_bounds(&mut node, layout, Part::Panel);
                    (fresh(), node)
                },
            };
            rows.push(id);
            nodes.push((id, node));
        }
        group.set_children(rows);
        nodes.push((group_id, group));
        children.push(group_id);
    }
    dialog.set_children(children);
    nodes.push((PANEL, dialog));
}
