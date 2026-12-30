// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The census of docs/design/accessibility-page-content.md: load the census page with
//! accessibility switched on, and print every node of the tree that Servo hands to its
//! embedder, with what AccessKit's own reader of trees (`accesskit_consumer`, the library
//! every platform adapter is built on) makes of it.
//!
//! This is a measuring tool, not a test of the browser: it asserts nothing about the
//! content of the tree. It was run as an integration test of the `servo` crate, because
//! that is where the embedder API can be driven without a window.
//!
//! Today the census is the test `components/servo/tests/accessibility_census.rs`, which with
//! `CENSUS_OUT` writes the same whole census: do not copy this file over it. The lines below
//! are how this one was run, when each test file was a program of its own (before issue #2318):
//!
//! ```text
//! cp docs/design/accessibility-page-content/census/accessibility_census.rs components/servo/tests/
//! cargo test -p servo --test accessibility_census -- --nocapture
//! ```
//!
//! `CENSUS_PAGE` names another page; `CENSUS_OUT` names a file to write the result to.

mod common;

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::rc::Rc;
use std::time::{Duration, Instant};

use accesskit::{NodeId, Role, TreeId, TreeUpdate};
use accesskit_consumer::{FilterResult, NodeRef, TreeChangeHandler, common_filter};
use servo::{LoadStatus, Opts, Preferences, WebViewBuilder};
use url::Url;

use crate::common::{ServoTest, WebViewDelegateImpl};

struct NoOpChangeHandler;

impl TreeChangeHandler for NoOpChangeHandler {
    fn node_added(&mut self, _: &NodeRef) {}
    fn node_updated(&mut self, _: &NodeRef, _: &NodeRef) {}
    fn focus_moved(&mut self, _: Option<&NodeRef>, _: Option<&NodeRef>) {}
    fn node_removed(&mut self, _: &NodeRef) {}
}

/// Cut `name: [ ... ]` or `name: Type { ... }` out of the debug text of a node, so that a
/// line stays readable. What is cut is reported in another form.
fn without_field(text: &str, name: &str) -> String {
    let needle = format!("{name}: ");
    let Some(start) = text.find(&needle) else {
        return text.to_owned();
    };
    let rest = &text[start + needle.len()..];
    let mut depth = 0usize;
    let mut end = rest.len();
    for (index, character) in rest.char_indices() {
        match character {
            '[' | '{' | '(' => depth += 1,
            ']' | '}' | ')' if depth > 0 => {
                depth -= 1;
                if depth == 0 {
                    end = index + 1;
                    break;
                }
            },
            ',' if depth == 0 => {
                end = index;
                break;
            },
            _ => {},
        }
    }
    let mut result = String::from(&text[..start]);
    let tail = rest[end..].trim_start_matches(", ");
    result.push_str(tail);
    result
}

fn describe(node: &NodeRef) -> String {
    let data = node.data();
    let mut text = format!("{data:?}");
    for field in ["children", "bounds", "transform"] {
        text = without_field(&text, field);
    }
    let text = text
        .trim_start_matches("Node { ")
        .trim_end_matches(" }")
        .trim_end_matches(',')
        .to_owned();

    let mut extra = String::new();
    if data.bounds().is_some() {
        extra.push_str(" has-bounds");
    }
    if let Some(name) = node.label() {
        if data.label().is_none() {
            let _ = write!(extra, " name-by-accesskit={name:?}");
        }
    }
    if node.supports_text_ranges() {
        let _ = write!(
            extra,
            " TEXT-RANGES text={:?}",
            node.document_range().text()
        );
    }
    if node.is_focusable(&common_filter) {
        extra.push_str(" focusable");
    }
    if node.is_invocable(&common_filter) {
        extra.push_str(" invocable");
    }
    format!("{text}{extra}")
}

fn print_raw(node: NodeRef, depth: usize, out: &mut String, roles: &mut BTreeMap<String, usize>) {
    let mark = match common_filter(&node) {
        FilterResult::Include => '+',
        FilterResult::ExcludeNode => '-',
        FilterResult::ExcludeSubtree => 'x',
    };
    *roles.entry(format!("{:?}", node.role())).or_default() += 1;
    let _ = writeln!(out, "{mark} {}{}", "  ".repeat(depth), describe(&node));
    for child in node.children() {
        print_raw(child, depth + 1, out, roles);
    }
}

/// The tree as a platform adapter walks it: only the nodes that pass AccessKit's filter,
/// each with the name the adapter would give it.
fn print_filtered(node: NodeRef, depth: usize, out: &mut String) {
    let data = node.data();
    let name = if node.label_comes_from_value() {
        node.value()
    } else {
        node.label()
    };
    let mut line = format!("{}{:?}", "  ".repeat(depth), node.role());
    if let Some(name) = name {
        let _ = write!(line, " {name:?}");
    } else {
        line.push_str(" (no name)");
    }
    if let Some(tag) = data.html_tag() {
        let _ = write!(line, " <{tag}");
        if let Some(id) = data.html_id() {
            let _ = write!(line, " id={id}");
        }
        line.push('>');
    }
    if !node.label_comes_from_value() {
        if let Some(value) = node.value() {
            let _ = write!(line, " value={value:?}");
        }
    }
    if let Some(toggled) = node.toggled() {
        let _ = write!(line, " toggled={toggled:?}");
    }
    if node.is_disabled() {
        line.push_str(" disabled");
    }
    if node.is_focusable(&common_filter) {
        line.push_str(" focusable");
    }
    if node.is_invocable(&common_filter) {
        line.push_str(" invocable");
    }
    if node.supports_text_ranges() {
        line.push_str(" text-ranges");
    }
    let _ = writeln!(out, "{line}");
    for child in node.filtered_children(common_filter) {
        print_filtered(child, depth + 1, out);
    }
}

fn build_tree(tree_updates: Vec<TreeUpdate>) -> accesskit_consumer::Tree {
    let tree_id = tree_updates[0].tree_id;

    // The window of an embedder: a root, and a node that the web view's tree is hung into.
    let root_node_id = NodeId(0x0);
    let graft_node_id = NodeId(0x1);
    let mut root_node = accesskit::Node::new(Role::Window);
    let mut graft_node = accesskit::Node::new(Role::GenericContainer);
    graft_node.set_tree_id(tree_id);
    root_node.set_children(vec![graft_node_id]);

    let root_update = TreeUpdate {
        nodes: vec![(root_node_id, root_node), (graft_node_id, graft_node)],
        tree: Some(accesskit::TreeInfo {
            root: root_node_id,
            toolkit_name: None,
            toolkit_version: None,
        }),
        tree_id: TreeId::ROOT,
        focus: root_node_id,
    };

    let mut tree = accesskit_consumer::Tree::new(root_update, true);
    for tree_update in tree_updates {
        tree.update_and_process_changes(tree_update, &mut NoOpChangeHandler);
    }
    tree
}

#[test]
fn census_of_the_accessibility_tree() {
    let page = std::env::var("CENSUS_PAGE").unwrap_or_else(|_| {
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../docs/design/accessibility-page-content/census/page.html"
        )
        .to_owned()
    });
    let page = std::fs::canonicalize(&page).expect("the census page should exist");
    let url = Url::from_file_path(&page).expect("the census page should have a file address");

    let servo_test = ServoTest::new_with_builder(|builder| {
        let preferences = Preferences {
            accessibility_enabled: true,
            ..Preferences::default()
        };
        builder.preferences(preferences).opts(Opts::default())
    });

    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(url)
        .build();
    webview.set_accessibility_active(true);

    let load_webview = webview.clone();
    servo_test.spin(|| load_webview.load_status() != LoadStatus::Complete);
    servo_test.spin(|| delegate.last_accesskit_tree_updates.borrow().len() < 3);

    // Give images, the frame and any late layout five more seconds, so that the tree is
    // the settled one.
    let settle_until = Instant::now() + Duration::from_secs(5);
    servo_test.spin(|| Instant::now() < settle_until);

    let updates: Vec<TreeUpdate> = delegate
        .last_accesskit_tree_updates
        .borrow_mut()
        .drain(..)
        .collect();
    let update_count = updates.len();
    let tree = build_tree(updates);
    let root = tree.state().root();

    let mut out = String::new();
    let _ = writeln!(out, "=== census of the accessibility tree");
    let _ = writeln!(out, "page: {}", page.file_name().unwrap().to_string_lossy());
    let _ = writeln!(out, "tree updates received: {update_count}");
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "=== every node, as Servo sent it (+ kept by AccessKit's filter, - passed over but its children kept, x left out with everything under it)"
    );
    let mut roles = BTreeMap::new();
    print_raw(root, 0, &mut out, &mut roles);
    let _ = writeln!(out);
    let _ = writeln!(out, "=== nodes by role");
    for (role, count) in &roles {
        let _ = writeln!(out, "{count:5}  {role}");
    }
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "=== the tree a platform adapter walks: the kept nodes, each with the name it would be given"
    );
    print_filtered(root, 0, &mut out);
    let _ = writeln!(out, "=== end of the census");

    println!("{out}");
    if let Ok(path) = std::env::var("CENSUS_OUT") {
        std::fs::write(&path, &out).expect("the census should be written");
    }
}
