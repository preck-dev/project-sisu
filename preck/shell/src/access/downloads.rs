// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The accessibility tree of the downloads: the button, its panel and the page.

use super::*;

/// The node of the stop with this number of the open downloads panel.
pub fn download_panel_stop_node(index: usize) -> NodeId {
    NodeId(DOWNLOAD_PANEL_STOP + index as u64)
}

/// The number of the stop of the downloads panel that a node stands for, if it is one.
pub fn download_panel_stop_of(node: NodeId) -> Option<usize> {
    let index = node.0.checked_sub(DOWNLOAD_PANEL_STOP)?;
    (index < DOWNLOAD_PAGE_ROW - DOWNLOAD_PANEL_STOP)
        .then(|| usize::try_from(index).ok())
        .flatten()
}

/// Where the nodes of a list of downloads are numbered from, and which parts of the window give
/// them their places: one for the panel and one for the page.
struct DownloadIds {
    row: u64,
    text: u64,
    stop: fn(usize) -> NodeId,
    whole: Part,
    row_part: fn(usize) -> Part,
    stop_part: fn(usize) -> Part,
}

/// What makes the nodes of one screen of downloads.
struct Made<'a> {
    screen: &'a DownloadScreen,
    /// The screen's stops, whose places number their nodes.
    stops: Vec<DownloadStop>,
    layout: &'a Layout,
    nodes: &'a mut Vec<(NodeId, Node)>,
    ids: DownloadIds,
}

impl Made<'_> {
    /// The node of a stop: a button, or the search field. A stop that is not on the screen has
    /// none.
    fn stop(&mut self, stop: DownloadStop) -> Option<NodeId> {
        let index = self.stops.iter().position(|other| *other == stop)?;
        let id = (self.ids.stop)(index);
        let name = self.screen.name_of(stop);
        let mut node = if stop == DownloadStop::Search {
            let mut node = Node::new(Role::SearchInput);
            node.set_value(self.screen.search.clone());
            node
        } else {
            Node::new(Role::Button)
        };
        node.set_label(name);
        node.add_action(Action::Click);
        node.add_action(Action::Focus);
        if let DownloadStop::More { row } = stop {
            let open = self
                .screen
                .rows
                .get(row)
                .is_some_and(|view| self.screen.menu == Some(view.id));
            node.set_expanded(open);
            node.add_action(Action::Expand);
            node.add_action(Action::Collapse);
        }
        set_bounds(&mut node, self.layout, (self.ids.stop_part)(index));
        self.nodes.push((id, node));
        Some(id)
    }

    /// Words that are not a control.
    fn words(&mut self, id: NodeId, role: Role, words: &str) -> NodeId {
        let mut node = Node::new(role);
        if role == Role::Label {
            node.set_value(words);
        } else {
            node.set_label(words);
        }
        set_bounds(&mut node, self.layout, self.ids.whole);
        self.nodes.push((id, node));
        id
    }

    /// A list of the rows in `rows`, named `name`.
    fn list(&mut self, id: NodeId, name: &str, rows: std::ops::Range<usize>) -> NodeId {
        let mut list = Node::new(Role::List);
        list.set_label(name);
        list.set_size_of_set(rows.len());
        set_bounds(&mut list, self.layout, self.ids.whole);
        let mut items = Vec::new();
        // The screen apart from `self`, whose nodes are added to while its rows are read.
        let screen = self.screen;
        for (place, index) in rows.enumerate() {
            let Some(row) = screen.rows.get(index) else {
                continue;
            };
            let row_id = NodeId(self.ids.row + index as u64);
            let text_id = NodeId(self.ids.text + index as u64);
            let mut item = Node::new(Role::ListItem);
            item.set_label(row.name.clone());
            item.set_description(row.description());
            item.set_position_in_set(place);
            let part = (self.ids.row_part)(index);
            set_bounds(&mut item, self.layout, part);
            let mut words = Node::new(Role::Label);
            words.set_value(row.description());
            set_bounds(&mut words, self.layout, part);
            self.nodes.push((text_id, words));
            let mut kids = vec![text_id];
            for stop in screen.row_stops(index) {
                kids.extend(self.stop(stop));
            }
            item.set_children(kids);
            self.nodes.push((row_id, item));
            items.push(row_id);
        }
        list.set_children(items);
        self.nodes.push((id, list));
        id
    }
}

/// The nodes of the panel, in the order it is read: the rows, "Show all downloads", "Clear the
/// list" and what that does not do.
fn panel_nodes(made: &mut Made<'_>) -> Vec<NodeId> {
    let mut children = Vec::new();
    if let Some(words) = made.screen.empty_words() {
        children.push(made.words(DOWNLOADS_PANEL_EMPTY, Role::Label, words));
    } else {
        let rows = 0..made.screen.rows.len();
        children.push(made.list(DOWNLOADS_PANEL_LIST, strings_downloads::LIST_NAME, rows));
    }
    children.extend(made.stop(DownloadStop::ShowAll));
    children.extend(made.stop(DownloadStop::Clear));
    if made.screen.total > 0 {
        children.push(made.words(
            DOWNLOADS_PANEL_NOTE,
            Role::Label,
            strings_downloads::CLEAR_NOTE,
        ));
    }
    children
}

/// The nodes of the page: the search field, the head, and each heading with its list.
fn page_nodes(made: &mut Made<'_>) -> Vec<NodeId> {
    let screen = made.screen;
    let mut children = Vec::new();
    children.extend(made.stop(DownloadStop::Search));
    children.push(made.words(DOWNLOADS_PAGE_TITLE, Role::Heading, screen.heading()));
    children.push(made.words(
        DOWNLOADS_PAGE_SENTENCE,
        Role::Label,
        strings_downloads::SENTENCE,
    ));
    children.extend(made.stop(DownloadStop::Clear));
    children.extend(made.stop(DownloadStop::OpenFolder));
    if let Some(words) = screen.empty_words() {
        children.push(made.words(DOWNLOADS_PAGE_EMPTY, Role::Label, words));
    }
    for (number, group) in screen.groups.iter().enumerate() {
        let heading = NodeId(DOWNLOAD_PAGE_HEADING + number as u64);
        let list = NodeId(DOWNLOAD_PAGE_LIST + number as u64);
        children.push(made.words(heading, Role::Heading, &group.heading));
        children.push(made.list(list, &group.heading, group.rows.clone()));
    }
    children
}

/// The nodes of the downloads button, of its panel while it is open, and of the page of
/// downloads while a tab shows it (rules DL5 to DL8 of `docs/design/ux/downloads.md`). The panel
/// is a dialog, and the page a document, named "Downloads"; each is made from the same data that
/// the window draws it from.
pub(super) fn downloads_nodes(state: &State, layout: &Layout, nodes: &mut Vec<(NodeId, Node)>) {
    if let Some(bar) = &state.downloads {
        let mut button = Node::new(Role::Button);
        button.set_label(bar.name.clone());
        button.set_expanded(bar.panel.is_some());
        button.add_action(Action::Expand);
        button.add_action(Action::Collapse);
        button.add_action(Action::Click);
        button.add_action(Action::Focus);
        set_bounds(&mut button, layout, Part::Downloads);
        nodes.push((DOWNLOADS_BUTTON, button));
        if let Some(screen) = &bar.panel {
            let mut dialog = Node::new(Role::Dialog);
            dialog.set_label(screen.heading());
            set_bounds(&mut dialog, layout, Part::DownloadsPanel);
            let children = panel_nodes(&mut Made {
                screen,
                stops: screen.stops(),
                layout,
                nodes,
                ids: DownloadIds {
                    row: DOWNLOAD_PANEL_ROW,
                    text: DOWNLOAD_PANEL_TEXT,
                    stop: download_panel_stop_node,
                    whole: Part::DownloadsPanel,
                    row_part: Part::DownloadsPanelRow,
                    stop_part: Part::DownloadsPanelStop,
                },
            });
            dialog.set_children(children);
            nodes.push((DOWNLOADS_PANEL, dialog));
        }
    }
    if let Some(screen) = &state.downloads_page {
        let mut document = Node::new(Role::Document);
        document.set_label(screen.heading());
        set_bounds(&mut document, layout, Part::DownloadsPage);
        let children = page_nodes(&mut Made {
            screen,
            stops: screen.stops(),
            layout,
            nodes,
            ids: DownloadIds {
                row: DOWNLOAD_PAGE_ROW,
                text: DOWNLOAD_PAGE_TEXT,
                stop: ours_button_node,
                whole: Part::DownloadsPage,
                row_part: |_| Part::DownloadsPage,
                stop_part: Part::DownloadsPageStop,
            },
        });
        document.set_children(children);
        nodes.push((DOWNLOADS_PAGE, document));
    }
}
