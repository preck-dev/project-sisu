// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The tests of the accessibility tree, by what they test.

use accesskit_consumer::{NodeRef, Tree, TreeChangeHandler};

use super::*;
use crate::broken::line;
use crate::broken::memory::Memory;
use crate::notice;
use crate::page::LoadFailure;
use crate::panel::Facts;
use crate::site::Connection;
use crate::site_button::Blocking;

mod address;
mod controls;
mod downloads;
mod failure_pages;
mod find;
mod group_menu;
mod keyboard;
mod menu;
mod node_numbers;
mod notification;
mod page_tree;
mod pages;
mod question;
mod report;
mod settings;
mod sidebar;
mod site_panel;
mod suggestions;
mod tab_menu;

struct NoChanges;

impl TreeChangeHandler for NoChanges {
    fn node_added(&mut self, _node: &NodeRef) {}
    fn node_updated(&mut self, _old: &NodeRef, _new: &NodeRef) {}
    fn focus_moved(&mut self, _old: Option<&NodeRef>, _new: Option<&NodeRef>) {}
    fn node_removed(&mut self, _node: &NodeRef) {}
}

fn state() -> State {
    State {
        window_buttons: Some(false),
        title: "Page one - Preck".to_owned(),
        tabs: vec!["Page one".to_owned()],
        active_tab: 0,
        groups: Vec::new(),
        can_go_back: true,
        can_go_forward: false,
        can_reload: true,
        stop: false,
        address: "http://example.org/".to_owned(),
        caret: None,
        site: crate::site_button::button(Connection::NotEncrypted, Some(Blocking::On), 3),
        panel: None,
        status: Some("Loading...".to_owned()),
        line: None,
        ours: None,
        report: None,
        private: false,
        private_page: false,
        start: None,
        page_stops: 0,
        focus: Focus::Page,
        page_tree: None,
        settings: None,
        side: None,
        question: None,
        blocked: None,
        notification: None,
        downloads: None,
        downloads_page: None,
        menu: None,
        select: None,
        page_message: None,
        tab_menu: None,
        group_menu: None,
        close_question: None,
        menu_dot: false,
        star: Star::default(),
        find: None,
        zoom: None,
        suggestions: None,
        bookmarks: None,
        history: None,
    }
}

fn layout() -> Layout {
    let rect = |x0: f64, y0: f64, x1: f64, y1: f64| Rect { x0, y0, x1, y1 };
    Layout {
        scale: 1.5,
        parts: HashMap::from([
            (Part::Tab(0), rect(6.0, 6.0, 120.0, 30.0)),
            (Part::Toolbar, rect(6.0, 36.0, 900.0, 76.0)),
            (Part::Button(Command::Back), rect(6.0, 40.0, 60.0, 72.0)),
            (
                Part::Button(Command::Forward),
                rect(66.0, 40.0, 140.0, 72.0),
            ),
            (
                Part::Button(Command::Reload),
                rect(146.0, 40.0, 210.0, 72.0),
            ),
            (Part::Site, rect(216.0, 40.0, 340.0, 72.0)),
            (Part::Address, rect(346.0, 40.0, 780.0, 72.0)),
            (Part::Page, rect(6.0, 82.0, 900.0, 600.0)),
            (Part::Status, rect(12.0, 560.0, 200.0, 590.0)),
        ]),
    }
}

/// Feeds the update to AccessKit's own reader, as an adapter would. It panics on a tree it
/// cannot accept.
fn read(state: &State, layout: &Layout) -> Tree {
    Tree::new(build(state, layout), true)
}

/// Every node under `node`, as (role, name, value). A name is what the system calls it:
/// the value, for a piece of text, and the label for anything else.
fn walk(node: NodeRef, found: &mut Vec<(Role, Option<String>, Option<String>)>) {
    let name = if node.label_comes_from_value() {
        node.value()
    } else {
        node.label()
    };
    found.push((node.role(), name, node.value()));
    for child in node.children() {
        walk(child, found);
    }
}

fn everything(state: &State) -> Vec<(Role, Option<String>, Option<String>)> {
    let tree = read(state, &layout());
    let mut found = Vec::new();
    walk(tree.state().root(), &mut found);
    found
}

fn named(found: &[(Role, Option<String>, Option<String>)], role: Role, name: &str) -> bool {
    found
        .iter()
        .any(|(r, n, _)| *r == role && n.as_deref() == Some(name))
}

/// The node of the update with this role and name.
fn node_named<'a>(update: &'a TreeUpdate, role: Role, name: &str) -> &'a Node {
    &update
        .nodes
        .iter()
        .find(|(_, node)| node.role() == role && node.label() == Some(name))
        .unwrap_or_else(|| panic!("no {role:?} named {name:?}\n{}", outline(update)))
        .1
}

fn open_panel(state: &mut State, view: View, count: u32) {
    let page = Facts {
        address: "https://www.example.org/guide/start",
        connection: Connection::Encrypted,
        blocking: Some(Blocking::On),
        count,
        waiting: None,
        view,
        list: None,
        open: &[],
    };
    state.panel = Some(Panel::new(&page));
}

/// The node that the tree reports as having the keyboard, with its name.
fn focused(state: &State) -> (NodeId, Option<String>) {
    let tree = read(state, &layout());
    let tree_state = tree.state();
    let node = tree_state.focus().expect("a focused node");
    assert!(node.is_focused());
    (node.locate().0, node.label())
}

fn page_tree(sent: bool, shown: bool) -> Option<PageTree> {
    Some(PageTree {
        id: TreeId(accesskit::Uuid::from_bytes([9; 16])),
        sent,
        shown,
    })
}

/// What UI Automation calls the type of a role (`accesskit_windows`, `control_type`), for the
/// roles that the window and the page of settings use.
fn uia_type(role: Role) -> &'static str {
    match role {
        Role::Window => "Window",
        Role::TitleBar => "Pane",
        Role::MenuBar => "MenuBar",
        Role::MenuItem => "MenuItem",
        Role::TabList => "Tab",
        Role::Tab => "TabItem",
        Role::Toolbar => "ToolBar",
        Role::Button | Role::Switch => "Button",
        Role::TextInput | Role::SearchInput => "Edit",
        Role::Group | Role::RadioGroup | Role::GenericContainer => "Group",
        Role::Status => "StatusBar",
        Role::Document => "Document",
        Role::Label | Role::Heading => "Text",
        Role::List => "List",
        Role::ListItem | Role::ListBoxOption => "ListItem",
        Role::ComboBox => "ComboBox",
        Role::RadioButton => "RadioButton",
        Role::CheckBox => "CheckBox",
        Role::Dialog => "Window",
        Role::Alert => "Text",
        other => panic!("no UI Automation type for {other:?} in this test"),
    }
}

/// The tree as `preck/shell/uia-expected-settings-tree.txt` writes it: the type that UI
/// Automation gives each node, its name (for a label, its text), and for the address field its
/// value, two spaces of indentation for each step in.
fn uia_lines(update: &TreeUpdate) -> String {
    let nodes: HashMap<NodeId, &Node> = update.nodes.iter().map(|(id, node)| (*id, node)).collect();
    fn walk(nodes: &HashMap<NodeId, &Node>, id: NodeId, depth: usize, out: &mut String) {
        let Some(node) = nodes.get(&id) else {
            return;
        };
        // The runs of text of the address field are the field's own text, and UI Automation
        // gives the field no children for them.
        if node.is_hidden() || node.role() == Role::TextRun {
            return;
        }
        let name = if node.role() == Role::Label {
            node.value().unwrap_or_default()
        } else {
            node.label().unwrap_or_default()
        };
        out.push_str(&"  ".repeat(depth));
        out.push_str(&format!("{} {name:?}", uia_type(node.role())));
        if node.role() == Role::TextInput {
            out.push_str(&format!(" value={:?}", node.value().unwrap_or_default()));
        }
        out.push('\n');
        for child in node.children() {
            walk(nodes, *child, depth + 1, out);
        }
    }
    let mut out = String::new();
    if let Some(info) = &update.tree {
        walk(&nodes, info.root, 0, &mut out);
    }
    out
}

/// The window as the Windows run starts it: `preck-shell.exe --profile FOLDER about:settings`,
/// with no lists, and so with the line that says that nothing is blocked.
fn settings_state() -> State {
    use crate::settings::describe::{describe, has_keyboard};
    use crate::settings::keys::Keymap;
    use crate::settings::page::{Facts, OpenAt, Page};
    use crate::settings::profile::Profile;
    use crate::settings::window;
    let context = window::context();
    let facts = Facts {
        version: "0.1.0".to_owned(),
        notices: vec![strings::settings::BLOCKER_NOT_STARTED.to_owned()],
        ..Facts::default()
    };
    let _ = Keymap::model();
    let page = Page::open(
        context.clone(),
        window::keymap(),
        Profile::new(&context),
        facts,
        OpenAt::Menu,
    );
    let items = describe(&page);
    let keyboard = items.iter().position(|item| has_keyboard(&page, item));
    State {
        window_buttons: Some(false),
        title: "Settings - Preck".to_owned(),
        tabs: vec!["Settings".to_owned()],
        active_tab: 0,
        groups: Vec::new(),
        can_go_back: false,
        can_go_forward: false,
        can_reload: false,
        stop: false,
        address: "about:settings".to_owned(),
        caret: None,
        site: crate::site_button::button(Connection::NotEncrypted, None, 0),
        panel: None,
        status: None,
        line: None,
        ours: None,
        report: None,
        private: false,
        private_page: false,
        start: None,
        page_stops: 0,
        focus: Focus::Page,
        page_tree: None,
        settings: Some(SettingsTree { items, keyboard }),
        side: None,
        question: None,
        blocked: None,
        notification: None,
        downloads: None,
        downloads_page: None,
        menu: None,
        select: None,
        page_message: None,
        tab_menu: None,
        group_menu: None,
        close_question: None,
        menu_dot: false,
        star: Star::default(),
        find: None,
        zoom: None,
        suggestions: None,
        bookmarks: None,
        history: None,
    }
}

/// A window with nothing on its page, to build the states of the tests of bookmarks from.
fn plain_state() -> State {
    State {
        settings: None,
        side: None,
        ..settings_state()
    }
}

fn failure(kind: crate::page::LoadFailureKind, address: &str, reason: &str) -> LoadFailure {
    LoadFailure {
        kind,
        reason: reason.to_owned(),
        address: address.to_owned(),
    }
}

fn row(buttons: &[line::Button], copied: bool) -> LineRow {
    LineRow {
        sentence: "This browser cannot open ftp addresses.".to_owned(),
        buttons: buttons.to_vec(),
        copied,
    }
}

fn page_of_ours(failure: &LoadFailure, bare: bool, open: bool) -> State {
    let screen = notice::screen_for(failure, bare, &Memory::default(), open);
    State {
        title: format!("{} - Preck", screen.heading),
        tabs: vec![screen.heading.clone()],
        private: false,
        private_page: false,
        start: None,
        page_stops: screen.buttons.len(),
        focus: if screen.buttons.is_empty() {
            Focus::Page
        } else {
            Focus::Stop(0)
        },
        ours: Some(screen),
        status: None,
        page_tree: page_tree(true, false),
        ..state()
    }
}

#[test]
fn a_group_is_said_in_words_and_a_folded_tab_is_not_in_the_tree() {
    let grouped = |folded| State {
        tabs: vec!["One".to_owned(), "Two".to_owned()],
        groups: vec![GroupFact {
            id: 3,
            name: "Research".to_owned(),
            folded,
            first: 1,
            count: 1,
        }],
        ..state()
    };
    let nodes = |folded| -> HashMap<NodeId, Node> {
        build(&grouped(folded), &layout())
            .nodes
            .into_iter()
            .collect()
    };
    let label = node_of(Focus::Group(3));
    let tab = node_of(Focus::Tab(1));
    let open = nodes(false);
    assert_eq!(open[&label].label(), Some("Tab group Research, 1 tab"));
    assert_eq!(open[&label].is_expanded(), Some(true));
    assert!(open[&label].supports_action(Action::Collapse));
    assert_eq!(open[&tab].label(), Some("Two, in group Research"));
    assert_eq!(
        open[&TAB_LIST].children(),
        [node_of(Focus::Tab(0)), label, tab, NEW_TAB]
    );
    let folded = nodes(true);
    assert_eq!(folded[&label].is_expanded(), Some(false));
    assert!(folded[&label].supports_action(Action::Expand));
    assert!(!folded.contains_key(&tab));
    // Nor does the list name it: a child without a node is a broken tree.
    assert_eq!(
        folded[&TAB_LIST].children(),
        [node_of(Focus::Tab(0)), label, NEW_TAB]
    );
    assert_eq!(folded[&TAB_LIST].size_of_set(), Some(1));
    assert_eq!(focus_of(label, 2), Some(Focus::Group(3)));
}

/// The question before closing and its two answers are where the window found them (issue
/// #2371).
#[test]
fn the_question_before_closing_has_places() {
    let mut state = state();
    state.close_question = Some(crate::close_question::Stop::Keep);
    let mut layout = layout();
    let parts = [
        (CLOSE_QUESTION, Part::CloseQuestion, 100.0),
        (
            CLOSE_KEEP,
            Part::CloseAnswer(crate::close_question::Stop::Keep),
            200.0,
        ),
        (
            CLOSE_CANCEL,
            Part::CloseAnswer(crate::close_question::Stop::Cancel),
            300.0,
        ),
    ];
    for (_, part, x0) in parts {
        layout.parts.insert(
            part,
            Rect {
                x0,
                y0: 10.0,
                x1: x0 + 50.0,
                y1: 40.0,
            },
        );
    }
    let update = build(&state, &layout);
    for (id, part, _) in parts {
        let (_, node) = update
            .nodes
            .iter()
            .find(|(node, _)| *node == id)
            .expect("a node");
        assert_eq!(node.bounds(), layout.parts.get(&part).copied(), "{part:?}");
    }
}
