// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The accessibility tree of the page of settings.

use super::*;

/// The settings page, when a tab shows it: the list of what it holds, and the item that has the
/// keyboard (`settings/describe.rs`). The tree of the page is made from this list, as the page
/// is drawn from it (rules ED1 to ED6 of the specification).
#[derive(Clone, Debug, PartialEq)]
pub struct SettingsTree {
    pub items: Vec<SettingsItem>,
    pub keyboard: Option<usize>,
}

/// The node of an item of the settings page.
pub fn settings_node(index: usize) -> NodeId {
    NodeId(SETTINGS_FIRST + index as u64)
}

/// The item of the settings page that a node stands for, if it is one.
pub fn settings_item_of(node: NodeId) -> Option<usize> {
    node.0
        .checked_sub(SETTINGS_FIRST)
        // The nodes from SUGGESTION_FIRST on belong to others, the sidebar among them.
        .filter(|index| *index < SUGGESTION_FIRST - SETTINGS_FIRST)
        .and_then(|index| usize::try_from(index).ok())
}

/// The nodes of the settings page: one for each item of the list, in the order it is read, put
/// inside the item above that stands one step less far in. The names and the types are those of
/// section 13 of its specification: a document named "Settings"; a text field named "Search
/// settings"; a list named "Categories" whose entries say their place and whether they are the
/// one shown; a switch whose name never says on or off; a group of two modes of which one is
/// chosen; a list that opens; and a dialog for a question (rules ED1 to ED6).
pub(super) fn settings_nodes(
    settings: &SettingsTree,
    layout: &Layout,
    nodes: &mut Vec<(NodeId, Node)>,
) {
    let items = &settings.items;
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); items.len()];
    let mut open: Vec<(u8, usize)> = Vec::new();
    for (index, item) in items.iter().enumerate() {
        while open.last().is_some_and(|(depth, _)| *depth >= item.depth) {
            open.pop();
        }
        if let Some((_, parent)) = open.last() {
            children[*parent].push(index);
        }
        open.push((item.depth, index));
    }

    // Where each item is, so that a screen reader's focus rectangle and a magnifier's tracking
    // land on it. An item drawn as a widget has the place the survey found for it. One that is
    // not drawn (the list of categories, a group) has the place of the items in it, and the
    // document the place of the page. Anything left has the place of the page.
    let page = layout.parts.get(&Part::Page).copied();
    let mut places: Vec<Option<Rect>> = vec![None; items.len()];
    for index in (0..items.len()).rev() {
        let own = layout.parts.get(&Part::Settings(index)).copied();
        let within = children[index]
            .iter()
            .filter_map(|child| places[*child])
            .reduce(|a, b| Rect {
                x0: a.x0.min(b.x0),
                y0: a.y0.min(b.y0),
                x1: a.x1.max(b.x1),
                y1: a.y1.max(b.y1),
            });
        places[index] = if matches!(items[index].kind, SettingsKind::Document) {
            page
        } else {
            own.or(within).or(page)
        };
    }

    for (index, item) in items.iter().enumerate() {
        let mut node = settings_item_node(item);
        if !item.description.is_empty() {
            node.set_description(item.description.join(" "));
        }
        if !children[index].is_empty() {
            node.set_children(
                children[index]
                    .iter()
                    .map(|child| settings_node(*child))
                    .collect::<Vec<_>>(),
            );
        }
        // AccessKit counts places from zero (the adapters add one) and reads the size of the set
        // from the item that holds the set, not from each member (the list of categories).
        if let Some((place, _)) = item.place {
            node.set_position_in_set(place.saturating_sub(1));
        }
        if let Some((_, of)) = children[index].iter().find_map(|child| items[*child].place) {
            node.set_size_of_set(of);
        }
        if let Some(rect) = places[index] {
            node.set_bounds(rect);
        }
        if item.stop.is_some() {
            node.add_action(Action::Focus);
            if !matches!(item.kind, SettingsKind::Search | SettingsKind::Field) {
                node.add_action(Action::Click);
            }
        }
        // "Details", and a list that opens unless it is greyed, offer the one of Expand and
        // Collapse that changes them (issues #2689 and #2706).
        let open = match item.kind {
            SettingsKind::Disclosure { open } => Some(open),
            SettingsKind::Choice { open } if !item.disabled => Some(open),
            _ => None,
        };
        if let Some(open) = open {
            node.add_action(if open {
                Action::Collapse
            } else {
                Action::Expand
            });
        }
        nodes.push((settings_node(index), node));
    }
}

fn settings_item_node(item: &SettingsItem) -> Node {
    let named = |role: Role| {
        let mut node = Node::new(role);
        node.set_label(item.name.clone());
        node
    };
    match item.kind {
        SettingsKind::Document => named(Role::Document),
        SettingsKind::Heading(level) => {
            let mut node = named(Role::Heading);
            node.set_level(usize::from(level));
            node
        },
        SettingsKind::Text => {
            let mut node = Node::new(Role::Label);
            node.set_value(item.name.clone());
            node
        },
        SettingsKind::Status => {
            let mut node = Node::new(Role::Label);
            node.set_value(item.name.clone());
            node.set_live(Live::Polite);
            node
        },
        SettingsKind::Search => {
            let mut node = named(Role::SearchInput);
            node.set_value(item.value.clone());
            node
        },
        SettingsKind::Field => {
            let mut node = named(Role::TextInput);
            node.set_value(item.value.clone());
            node
        },
        SettingsKind::Button => named(Role::Button),
        SettingsKind::Disclosure { open } => {
            let mut node = named(Role::Button);
            node.set_expanded(open);
            node
        },
        SettingsKind::Categories => named(Role::List),
        SettingsKind::Category { selected } => {
            let mut node = named(Role::ListItem);
            node.set_selected(selected);
            node
        },
        SettingsKind::Switch { on } => {
            let mut node = named(Role::Switch);
            node.set_toggled(Toggled::from(on));
            node
        },
        SettingsKind::Choice { open } => {
            let mut node = named(Role::ComboBox);
            node.set_value(item.value.clone());
            node.set_expanded(open);
            if item.disabled {
                node.set_disabled();
            }
            node
        },
        SettingsKind::Option { current, .. } => {
            let mut node = named(Role::ListBoxOption);
            node.set_selected(current);
            node
        },
        SettingsKind::ModeGroup => named(Role::RadioGroup),
        SettingsKind::Mode { chosen, .. } => {
            let mut node = named(Role::RadioButton);
            node.set_toggled(Toggled::from(chosen));
            node
        },
        SettingsKind::List => named(Role::List),
        SettingsKind::Row => named(Role::ListItem),
        SettingsKind::CheckBox { ticked } => {
            let mut node = named(Role::CheckBox);
            node.set_toggled(Toggled::from(ticked));
            node
        },
        SettingsKind::Dialog => named(Role::Dialog),
        SettingsKind::Group => named(Role::Group),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::describe::describe;
    use crate::settings::keys::Keymap;
    use crate::settings::page::{Facts, OpenAt, Page};
    use crate::settings::profile::{Context, Profile};
    use crate::settings::tree::Cat;

    #[test]
    fn a_greyed_choice_is_disabled_in_the_tree() {
        for (palette, greyed) in [("fjord", false), ("kaamos", true)] {
            let context = Context::model();
            let profile = Profile::new(&context).with_own(&[("appearance.palette", palette)]);
            let mut page = Page::open(
                context,
                Keymap::model(),
                profile,
                Facts::default(),
                OpenAt::Menu,
            );
            page.show_category(Cat::Appearance);
            let choice = describe(&page)
                .into_iter()
                .find(|item| item.name == crate::strings::settings::THEME_NAME)
                .expect("the choice of light or dark");
            assert_eq!(
                settings_item_node(&choice).is_disabled(),
                greyed,
                "{palette}"
            );
        }
    }
}
