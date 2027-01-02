// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The accessibility tree of the pages of bookmarks and of history, which share their list, and
//! of the star that keeps a page.

use super::*;

/// The bookmarks page, when a tab shows it: the list of what it holds, and the item that has the
/// keyboard (`bookmarks/describe.rs`), as for the settings page.
#[derive(Clone, Debug, PartialEq)]
pub struct BookmarksTree {
    pub items: Vec<BookmarkItem>,
    pub keyboard: Option<usize>,
}

/// The node of an item of the bookmarks page.
pub fn bookmarks_node(index: usize) -> NodeId {
    NodeId(BOOKMARKS_FIRST + index as u64)
}

/// The item of the bookmarks page that a node stands for, if it is one.
pub fn bookmarks_item_of(node: NodeId) -> Option<usize> {
    node.0
        .checked_sub(BOOKMARKS_FIRST)
        .filter(|index| *index < LIST_SPAN)
        .and_then(|index| usize::try_from(index).ok())
}

/// The history page, when a tab shows it: the list of what it holds, and the item that has the
/// keyboard (`history/describe.rs`), as for the bookmarks page.
#[derive(Clone, Debug, PartialEq)]
pub struct HistoryTree {
    pub items: Vec<HistoryItem>,
    pub keyboard: Option<usize>,
}

/// The node of an item of the history page.
pub fn history_node(index: usize) -> NodeId {
    NodeId(HISTORY_FIRST + index as u64)
}

/// The item of the history page that a node stands for, if it is one.
pub fn history_item_of(node: NodeId) -> Option<usize> {
    node.0
        .checked_sub(HISTORY_FIRST)
        .filter(|index| *index < 10_000)
        .and_then(|index| usize::try_from(index).ok())
}

/// The star of the address field: whether it can be pressed (the page is of a kind that is kept)
/// and whether the page is kept (rule BK1).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Star {
    pub available: bool,
    pub kept: bool,
}

impl Star {
    /// The name of the star: it changes with the page being kept, and never with its being
    /// available (rule BK1); what it cannot do is in its description.
    pub fn name(self) -> &'static str {
        if self.kept {
            strings::bookmarks::STAR_EDIT
        } else {
            strings::bookmarks::STAR_ADD
        }
    }
}

/// What the new tab page shows, for the tree (`new_tab_view.rs`). Its nodes are the stops of the
/// page, numbered as `start_page::stops` numbers them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StartTree {
    /// The controls of the row of tiles and of what is under it, with the text of a field.
    pub stops: Vec<(String, Option<String>)>,
    /// How many of them are tiles.
    pub tiles: usize,
    /// The line under the row.
    pub note: Option<String>,
    /// The search field: its name and its text.
    pub search: Option<(String, String)>,
    pub blocked: Option<u64>,
    pub closed: Vec<String>,
    /// "Customise this page" is open.
    pub customising: bool,
    /// The switches and choices of its panel.
    pub panel: Vec<StartChoice>,
}

/// A switch or a choice of the panel.
#[derive(Clone, Debug, PartialEq)]
pub struct StartChoice {
    pub name: String,
    pub on: bool,
    /// One of the backgrounds, of which one is chosen; else a switch.
    pub one_of: bool,
}

impl StartTree {
    /// How many stops the page has. "Customise this page" is always one.
    pub fn count(&self) -> usize {
        self.stops.len() +
            usize::from(self.search.is_some()) +
            self.closed.len() +
            1 +
            self.panel.len()
    }
}

/// The nodes of the new tab page, under one document.
pub(super) fn start_nodes(tree: &StartTree, layout: &Layout, nodes: &mut Vec<(NodeId, Node)>) {
    let mut stops = Vec::new();
    for (index, (name, value)) in tree.stops.iter().enumerate() {
        let mut node = Node::new(if value.is_some() {
            Role::TextInput
        } else {
            Role::Button
        });
        node.set_label(name.clone());
        if index < tree.tiles {
            node.set_description(strings::NEW_TAB_SITES);
        }
        match value {
            Some(value) => {
                node.set_value(value.clone());
                node.add_action(Action::SetValue);
            },
            None => node.add_action(Action::Click),
        }
        stops.push(node);
    }
    if let Some((name, value)) = &tree.search {
        let mut node = Node::new(Role::TextInput);
        node.set_label(name.clone());
        node.set_value(value.clone());
        node.add_action(Action::SetValue);
        stops.push(node);
    }
    for name in &tree.closed {
        let mut node = Node::new(Role::Button);
        node.set_label(name.clone());
        node.set_description(strings::RECENTLY_CLOSED);
        node.add_action(Action::Click);
        stops.push(node);
    }
    let mut customise = Node::new(Role::Button);
    customise.set_label(strings::CUSTOMISE);
    customise.set_expanded(tree.customising);
    customise.add_action(Action::Click);
    customise.add_action(if tree.customising {
        Action::Collapse
    } else {
        Action::Expand
    });
    stops.push(customise);
    for choice in &tree.panel {
        let mut node = Node::new(if choice.one_of {
            Role::RadioButton
        } else {
            Role::Switch
        });
        node.set_label(choice.name.clone());
        if choice.one_of {
            node.set_description(strings::BACKGROUND);
        }
        node.set_toggled(Toggled::from(choice.on));
        node.add_action(Action::Click);
        stops.push(node);
    }
    let mut children = Vec::new();
    for (index, mut node) in stops.into_iter().enumerate() {
        set_bounds(&mut node, layout, Part::OursButton(index));
        node.add_action(Action::Focus);
        children.push(ours_button_node(index));
        nodes.push((ours_button_node(index), node));
    }
    if let Some(words) = &tree.note {
        let mut node = Node::new(Role::Label);
        node.set_value(words.clone());
        node.set_live(Live::Polite);
        set_bounds(&mut node, layout, Part::Ours);
        children.push(START_SITES_NOTE);
        nodes.push((START_SITES_NOTE, node));
    }
    if let Some(count) = tree.blocked {
        let mut node = Node::new(Role::Label);
        node.set_value(format!(
            "{}: {count} {}",
            strings::BLOCKED_CARD,
            strings::BLOCKED_CARD_NOTE
        ));
        set_bounds(&mut node, layout, Part::Ours);
        children.push(START_BLOCKED);
        nodes.push((START_BLOCKED, node));
    }
    let mut page = Node::new(Role::Document);
    page.set_label(strings::NO_TITLE);
    page.set_children(children);
    set_bounds(&mut page, layout, Part::Ours);
    nodes.push((START_PAGE, page));
}

/// The nodes of the bookmarks page: one for each item of the list, in the order it is read, put
/// inside the item above that stands one step less far in (section 3 of
/// `docs/design/ux/bookmarks.md`), as for the settings page.
pub(super) fn bookmarks_nodes(
    tree: &BookmarksTree,
    layout: &Layout,
    nodes: &mut Vec<(NodeId, Node)>,
) {
    page_nodes(&tree.items, BOOKMARKS_FIRST, Part::Bookmarks, layout, nodes);
}

/// What the tree needs of an item of a page of the window's own that is a list: the bookmarks
/// page and the history page are both made of items like these.
pub(super) trait PageItem {
    fn depth(&self) -> u8;
    fn kind(&self) -> BookmarkKind;
    fn name(&self) -> &str;
    fn value(&self) -> &str;
    fn description(&self) -> &[String];
    fn place(&self) -> Option<(usize, usize)>;
    fn has_stop(&self) -> bool;
    /// Whether what a button opens is open (the dots of a row).
    fn expanded(&self) -> Option<bool> {
        None
    }
    /// Whether a choice is chosen or a box ticked (the history page's form).
    fn checked(&self) -> bool {
        false
    }
}

impl PageItem for BookmarkItem {
    fn depth(&self) -> u8 {
        self.depth
    }
    fn kind(&self) -> BookmarkKind {
        self.kind
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn value(&self) -> &str {
        &self.value
    }
    fn description(&self) -> &[String] {
        &self.description
    }
    fn place(&self) -> Option<(usize, usize)> {
        self.place
    }
    fn has_stop(&self) -> bool {
        self.stop.is_some()
    }
    fn expanded(&self) -> Option<bool> {
        self.expanded
    }
}

impl PageItem for HistoryItem {
    fn depth(&self) -> u8 {
        self.depth
    }
    fn kind(&self) -> BookmarkKind {
        self.kind
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn value(&self) -> &str {
        &self.value
    }
    fn description(&self) -> &[String] {
        &self.description
    }
    fn place(&self) -> Option<(usize, usize)> {
        self.place
    }
    fn has_stop(&self) -> bool {
        self.stop.is_some()
    }
    fn checked(&self) -> bool {
        self.checked
    }
    fn expanded(&self) -> Option<bool> {
        self.expanded
    }
}

/// The nodes of a list page: the nodes are numbered from `first`, and the place of an item that
/// the window found is `part(its number)`.
pub(super) fn page_nodes<I: PageItem>(
    items: &[I],
    first: u64,
    part: fn(usize) -> Part,
    layout: &Layout,
    nodes: &mut Vec<(NodeId, Node)>,
) {
    let node_of = |index: usize| NodeId(first + index as u64);
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); items.len()];
    let mut open: Vec<(u8, usize)> = Vec::new();
    for (index, item) in items.iter().enumerate() {
        while open.last().is_some_and(|(depth, _)| *depth >= item.depth()) {
            open.pop();
        }
        if let Some((_, parent)) = open.last() {
            children[*parent].push(index);
        }
        open.push((item.depth(), index));
    }
    let page = layout.parts.get(&Part::Page).copied();
    let mut places: Vec<Option<Rect>> = vec![None; items.len()];
    for index in (0..items.len()).rev() {
        let own = layout.parts.get(&part(index)).copied();
        let within = children[index]
            .iter()
            .filter_map(|child| places[*child])
            .reduce(|a, b| a.union(b));
        places[index] = if matches!(items[index].kind(), BookmarkKind::Document) {
            page
        } else {
            own.or(within).or(page)
        };
    }
    for (index, item) in items.iter().enumerate() {
        let mut node = page_item_node(item);
        if !item.description().is_empty() {
            node.set_description(item.description().join(" "));
        }
        if !children[index].is_empty() {
            node.set_children(
                children[index]
                    .iter()
                    .map(|child| node_of(*child))
                    .collect::<Vec<_>>(),
            );
        }
        if let Some((place, _)) = item.place() {
            node.set_position_in_set(place.saturating_sub(1));
        }
        if let Some((_, of)) = children[index]
            .iter()
            .find_map(|child| items[*child].place())
        {
            node.set_size_of_set(of);
        }
        if let Some(rect) = places[index] {
            node.set_bounds(rect);
        }
        // A folder and the dots of a row offer the one of Expand and Collapse that changes them
        // (issue #2706).
        if let Some(expanded) = item.expanded() {
            node.set_expanded(expanded);
            node.add_action(if expanded {
                Action::Collapse
            } else {
                Action::Expand
            });
        }
        if item.has_stop() {
            node.add_action(Action::Focus);
            if !matches!(item.kind(), BookmarkKind::Search | BookmarkKind::Field) {
                node.add_action(Action::Click);
            }
        }
        nodes.push((node_of(index), node));
    }
}

fn page_item_node(item: &impl PageItem) -> Node {
    let named = |role: Role| {
        let mut node = Node::new(role);
        node.set_label(item.name().to_owned());
        node
    };
    match item.kind() {
        BookmarkKind::Document => named(Role::Document),
        BookmarkKind::Heading => {
            let mut node = named(Role::Heading);
            node.set_level(1);
            node
        },
        BookmarkKind::Subheading => {
            let mut node = named(Role::Heading);
            node.set_level(2);
            node
        },
        BookmarkKind::Text => {
            let mut node = Node::new(Role::Label);
            node.set_value(item.name().to_owned());
            node
        },
        BookmarkKind::Status => {
            let mut node = Node::new(Role::Label);
            node.set_value(item.name().to_owned());
            node.set_live(Live::Polite);
            node
        },
        BookmarkKind::Search => {
            let mut node = named(Role::SearchInput);
            node.set_value(item.value().to_owned());
            node
        },
        BookmarkKind::Field => {
            let mut node = named(Role::TextInput);
            node.set_value(item.value().to_owned());
            node
        },
        BookmarkKind::Button => named(Role::Button),
        BookmarkKind::Radio | BookmarkKind::Check => {
            let mut node = named(if item.kind() == BookmarkKind::Radio {
                Role::RadioButton
            } else {
                Role::CheckBox
            });
            node.set_toggled(Toggled::from(item.checked()));
            node
        },
        BookmarkKind::List => named(Role::List),
        BookmarkKind::Row => named(Role::ListItem),
        BookmarkKind::Group => named(Role::Group),
    }
}
