// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The page census as a check (issue #158; `docs/design/accessibility-page-content.md`,
//! section 12, item 1; `docs/checks.md`, "The page census").
//!
//! It loads the census page (`page.html` in `docs/design/accessibility-page-content/census/`)
//! with accessibility switched on, collects the tree that Servo hands to its embedder, and
//! does two things with it.
//!
//! 1. **The rule of issue #72, whatever the expected file says.** The characters of the
//!    password on the page (`secret`) must not appear in any node, and the words of the two
//!    paragraphs that the page hides (`invisible` and `hidden-aria`) must not appear in a node
//!    that AccessKit's reader keeps, or in or under a node that offers text.
//! 2. **The tree a platform adapter walks**, with roles, names and `id`s, must equal
//!    `expected-tree.txt` beside the page. When it does not, the test fails and prints the
//!    lines that differ.
//!
//! `CENSUS_UPDATE=1` writes the tree that was found into the expected file instead of failing
//! on the second. The rule of the first is checked first, and still fails. Read the difference
//! before keeping it. `CENSUS_OUT=<file>` also writes the whole census (every node as Servo
//! sent it, as in the measuring program of the design document) to a file.
//!
//! This file is the only addition to Servo's own directories. It changes nothing of Servo's.

use std::fmt::Write as _;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use accesskit::{Node, NodeId, Role, TreeId, TreeInfo, TreeUpdate};
use accesskit_consumer::{FilterResult, NodeRef, Tree, TreeChangeHandler, common_filter};
use servo::{LoadStatus, Opts, Preferences, WebViewBuilder};
use url::Url;

use crate::common::{ServoTest, WebViewDelegateImpl};

/// What the page puts into its password field (`input-password`). It must reach no node.
const PASSWORD: &str = "secret";

/// The words of `invisible` (`visibility: hidden`) and of `hidden-aria` (`aria-hidden`) in
/// the census page. They must not be offered: not in a node that is kept, not in or under a
/// node that offers text. The test also checks that the page still holds them, so that a
/// change to the page cannot make the rule empty.
const HIDDEN_WORDS: [&str; 2] = [
    "Words that are not visible",
    "Words hidden from assistive tools",
];

struct NoOpChangeHandler;

impl TreeChangeHandler for NoOpChangeHandler {
    fn node_added(&mut self, _: &NodeRef) {}
    fn node_updated(&mut self, _: &NodeRef, _: &NodeRef) {}
    fn focus_moved(&mut self, _: Option<&NodeRef>, _: Option<&NodeRef>) {}
    fn node_removed(&mut self, _: &NodeRef) {}
}

fn census_directory() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/design/accessibility-page-content/census")
}

// ---------------------------------------------------------------------------------------
// Reading the tree
// ---------------------------------------------------------------------------------------

/// The tree as a platform adapter walks it: only the nodes that pass AccessKit's filter, each
/// with the name it would be given, one line each, two spaces of indentation to a level.
fn render_walked_tree(node: NodeRef, depth: usize, out: &mut String) {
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
        render_walked_tree(child, depth + 1, out);
    }
}

/// Cut `name: [ ... ]` or `name: Type { ... }` out of the debug text of a node, so that a
/// line stays readable.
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
    result.push_str(rest[end..].trim_start_matches(", "));
    result
}

/// Every node as Servo sent it, marked `+` if AccessKit's reader keeps it, `-` if it is
/// passed over and its children kept, `x` if it is left out with everything under it. For
/// the person who reads a failure; it is not compared.
fn render_every_node(node: NodeRef, depth: usize, out: &mut String) {
    let mark = match common_filter(&node) {
        FilterResult::Include => '+',
        FilterResult::ExcludeNode => '-',
        FilterResult::ExcludeSubtree => 'x',
    };
    let mut text = format!("{:?}", node.data());
    for field in ["children", "bounds", "transform"] {
        text = without_field(&text, field);
    }
    let text = text
        .trim_start_matches("Node { ")
        .trim_end_matches(" }")
        .trim_end_matches(',');
    let _ = writeln!(out, "{mark} {}{text}", "  ".repeat(depth));
    for child in node.children() {
        render_every_node(child, depth + 1, out);
    }
}

/// Everything a node says that a platform could be given: all of its properties as they are
/// written in the debug form, the name AccessKit works out for it, its value, and, for a node
/// that offers text, all of the text. Lower case, so that the comparison ignores case.
fn what_a_node_says(node: &NodeRef) -> String {
    let mut text = format!("{:?}", node.data());
    for part in [node.label(), node.value()].into_iter().flatten() {
        text.push('\n');
        text.push_str(&part);
    }
    if node.supports_text_ranges() {
        text.push('\n');
        text.push_str(&node.document_range().text());
    }
    text.to_lowercase()
}

/// The rule of issue #72, for the whole tree as Servo sent it. Returns one line for each
/// breach, empty if there is none.
fn breaches_of_the_rule(tree: &Tree) -> Vec<String> {
    let mut breaches = Vec::new();
    check_node(tree.state().root(), false, &mut breaches);
    breaches
}

/// `offers_text` is true when this node or one above it offers text.
fn check_node(node: NodeRef, offers_text_above: bool, breaches: &mut Vec<String>) {
    let offers_text = offers_text_above || node.supports_text_ranges();
    let kept = common_filter(&node) == FilterResult::Include;
    let says = what_a_node_says(&node);
    let describe = || {
        let tag = node.data().html_tag().unwrap_or("-");
        let id = node.data().html_id().unwrap_or("-");
        format!("{:?} <{tag} id={id}>", node.role())
    };

    if says.contains(&PASSWORD.to_lowercase()) {
        breaches.push(format!(
            "the password's characters ({PASSWORD:?}) are in the node {}",
            describe()
        ));
    }
    if kept || offers_text {
        for words in HIDDEN_WORDS {
            if says.contains(&words.to_lowercase()) {
                let where_it_is = if kept {
                    "a node that is kept"
                } else {
                    "a node in or under one that offers text"
                };
                breaches.push(format!(
                    "the hidden words {words:?} are in {where_it_is}: {}",
                    describe()
                ));
            }
        }
    }
    for child in node.children() {
        check_node(child, offers_text, breaches);
    }
}

// ---------------------------------------------------------------------------------------
// Comparing with the expected file
// ---------------------------------------------------------------------------------------

/// The expected file without its comment lines (those that start with `#`).
fn without_comments(text: &str) -> String {
    let mut out = String::new();
    for line in text.lines().filter(|line| !line.starts_with('#')) {
        out.push_str(line);
        out.push('\n');
    }
    out
}

/// A difference between two texts, line by line: `-` for a line only the expected text has,
/// `+` for a line only the found text has, and two lines of the text that agrees on each side
/// of a change. Empty if the two are equal.
fn line_difference(expected: &str, found: &str) -> String {
    let expected: Vec<&str> = expected.lines().collect();
    let found: Vec<&str> = found.lines().collect();
    let (n, m) = (expected.len(), found.len());

    // The longest common run of lines, worked out from the end.
    let mut common = vec![vec![0usize; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            common[i][j] = if expected[i] == found[j] {
                common[i + 1][j + 1] + 1
            } else {
                common[i + 1][j].max(common[i][j + 1])
            };
        }
    }
    let mut lines: Vec<(char, &str)> = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < n || j < m {
        if i < n && j < m && expected[i] == found[j] {
            lines.push((' ', expected[i]));
            i += 1;
            j += 1;
        } else if j == m || (i < n && common[i + 1][j] >= common[i][j + 1]) {
            lines.push(('-', expected[i]));
            i += 1;
        } else {
            lines.push(('+', found[j]));
            j += 1;
        }
    }

    const CONTEXT: usize = 2;
    let shown: Vec<bool> = (0..lines.len())
        .map(|index| {
            let from = index.saturating_sub(CONTEXT);
            let to = (index + CONTEXT + 1).min(lines.len());
            lines[from..to].iter().any(|(mark, _)| *mark != ' ')
        })
        .collect();
    if !lines.iter().any(|(mark, _)| *mark != ' ') {
        return String::new();
    }
    let mut out = String::new();
    let mut skipped = false;
    for (index, (mark, line)) in lines.iter().enumerate() {
        if shown[index] {
            let _ = writeln!(out, "{mark} {line}");
            skipped = false;
        } else if !skipped {
            out.push_str("  ...\n");
            skipped = true;
        }
    }
    out
}

// ---------------------------------------------------------------------------------------
// The census itself
// ---------------------------------------------------------------------------------------

/// The window of an embedder: a root, and a node that the web view's tree is hung into.
fn build_tree(tree_updates: Vec<TreeUpdate>) -> Tree {
    let tree_id = tree_updates[0].tree_id;

    let root_node_id = NodeId(0x0);
    let graft_node_id = NodeId(0x1);
    let mut root_node = Node::new(Role::Window);
    let mut graft_node = Node::new(Role::GenericContainer);
    graft_node.set_tree_id(tree_id);
    root_node.set_children(vec![graft_node_id]);

    let root_update = TreeUpdate {
        nodes: vec![(root_node_id, root_node), (graft_node_id, graft_node)],
        tree: Some(TreeInfo {
            root: root_node_id,
            toolkit_name: None,
            toolkit_version: None,
        }),
        tree_id: TreeId::ROOT,
        focus: root_node_id,
    };

    let mut tree = Tree::new(root_update, true);
    for tree_update in tree_updates {
        tree.update_and_process_changes(tree_update, &mut NoOpChangeHandler);
    }
    tree
}

fn walked_tree_of(tree: &Tree) -> String {
    let mut out = String::new();
    render_walked_tree(tree.state().root(), 0, &mut out);
    out
}

#[test]
fn census_of_the_accessibility_tree() {
    let directory = census_directory();
    let page_path =
        std::fs::canonicalize(directory.join("page.html")).expect("the census page should exist");
    let page_text = std::fs::read_to_string(&page_path).expect("the census page should be text");
    // The rule is empty if the page no longer holds what it is about.
    assert!(
        page_text.contains(&format!("value=\"{PASSWORD}\"")) &&
            page_text.contains("type=\"password\""),
        "the census page must hold a password field whose value is {PASSWORD:?}"
    );
    for words in HIDDEN_WORDS {
        assert!(
            page_text.contains(words),
            "the census page must still hold the hidden words {words:?}"
        );
    }
    let url = Url::from_file_path(&page_path).expect("the census page should have a file address");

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

    // Wait for the tree to settle (images and late layout): read it once a second, and take
    // it when three readings in a row are the same and three seconds have passed.
    let started = Instant::now();
    let mut updates: Vec<TreeUpdate> = Vec::new();
    let mut previous = String::new();
    let mut unchanged = 0;
    let tree = loop {
        let until = Instant::now() + Duration::from_secs(1);
        servo_test.spin(|| Instant::now() < until);
        updates.extend(delegate.last_accesskit_tree_updates.borrow_mut().drain(..));
        let tree = build_tree(updates.clone());
        let walked = walked_tree_of(&tree);
        if walked == previous {
            unchanged += 1;
        } else {
            unchanged = 0;
            previous = walked;
        }
        if unchanged >= 2 && started.elapsed() >= Duration::from_secs(3) {
            break tree;
        }
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "the census page's tree did not settle in 60 seconds"
        );
    };

    let walked = walked_tree_of(&tree);
    let mut every_node = String::new();
    render_every_node(tree.state().root(), 0, &mut every_node);
    if let Ok(path) = std::env::var("CENSUS_OUT") {
        let mut census = String::new();
        let _ = writeln!(
            census,
            "=== every node, as Servo sent it (+ kept by AccessKit's filter, - passed over but its \
             children kept, x left out with everything under it)"
        );
        census.push_str(&every_node);
        let _ = writeln!(census, "\n=== the tree a platform adapter walks");
        census.push_str(&walked);
        std::fs::write(&path, census).expect("the census should be written");
    }

    // 1. The rule of issue #72. It does not depend on the expected file.
    let breaches = breaches_of_the_rule(&tree);
    assert!(
        breaches.is_empty(),
        "the census page's tree breaks the rule of issue #72:\n  {}\n\n\
         every node, as Servo sent it:\n{every_node}",
        breaches.join("\n  ")
    );

    // 2. The tree a platform adapter walks, against the expected file.
    let expected_path = directory.join("expected-tree.txt");
    if std::env::var("CENSUS_UPDATE").is_ok_and(|value| value == "1") {
        let comments: String = std::fs::read_to_string(&expected_path)
            .unwrap_or_default()
            .lines()
            .filter(|line| line.starts_with('#'))
            .map(|line| format!("{line}\n"))
            .collect();
        std::fs::write(&expected_path, format!("{comments}{walked}"))
            .expect("the expected file should be written");
        println!("CENSUS_UPDATE=1: wrote {}", expected_path.display());
        return;
    }
    let expected = without_comments(
        &std::fs::read_to_string(&expected_path).expect("the expected file should exist"),
    );
    let difference = line_difference(&expected, &walked);
    assert!(
        difference.is_empty(),
        "the tree of the census page differs from expected-tree.txt in \
         docs/design/accessibility-page-content/census/ (- is expected, + is found):\n\n\
         {difference}\nRead the difference. If it is what a Servo change was meant to bring, \
         run the test again with CENSUS_UPDATE=1 and commit the file (docs/checks.md, \"The page \
         census\"). Every node, as Servo sent it:\n{every_node}"
    );
}

// ---------------------------------------------------------------------------------------
// Tests of the check itself: it has to fail when it should. They need no engine.
// ---------------------------------------------------------------------------------------

/// A tree of a window, with `window_children` as its children, and the nodes given.
fn small_tree(window_children: &[u64], nodes: Vec<(u64, Node)>) -> Tree {
    let mut window = Node::new(Role::Window);
    window.set_children(
        window_children
            .iter()
            .map(|id| NodeId(*id))
            .collect::<Vec<_>>(),
    );
    let mut all = vec![(NodeId(0), window)];
    all.extend(nodes.into_iter().map(|(id, node)| (NodeId(id), node)));
    Tree::new(
        TreeUpdate {
            nodes: all,
            tree: Some(TreeInfo {
                root: NodeId(0),
                toolkit_name: None,
                toolkit_version: None,
            }),
            tree_id: TreeId::ROOT,
            focus: NodeId(0),
        },
        true,
    )
}

fn named(role: Role, id: &str, label: &str) -> Node {
    let mut node = Node::new(role);
    node.set_html_tag("p");
    node.set_html_id(id);
    node.set_label(label);
    node
}

/// A text run with the text it carries and the length of each of its characters.
fn text_run(text: &str) -> Node {
    let mut run = Node::new(Role::TextRun);
    run.set_value(text);
    run.set_character_lengths(
        text.chars()
            .map(|character| character.len_utf8() as u8)
            .collect::<Vec<_>>(),
    );
    run.set_word_starts(vec![0u8]);
    run
}

#[test]
fn the_rule_lets_a_tree_without_the_forbidden_words_pass() {
    let mut paragraph = named(Role::Paragraph, "p", "");
    paragraph.set_children(vec![NodeId(2)]);
    let tree = small_tree(&[1], vec![(1, paragraph), (2, text_run("Ordinary words."))]);
    assert_eq!(breaches_of_the_rule(&tree), Vec::<String>::new());
}

#[test]
fn the_rule_fails_on_the_password_in_any_node() {
    // In a name, in a value, and in a node that AccessKit's reader passes over.
    for (role, label, value) in [
        (Role::Paragraph, "my Secret", None),
        (Role::TextInput, "Password", Some("secret")),
        (Role::GenericContainer, "", Some("a secret")),
    ] {
        let mut node = named(role, "input-password", label);
        if let Some(value) = value {
            node.set_value(value);
        }
        let tree = small_tree(&[1], vec![(1, node)]);
        let breaches = breaches_of_the_rule(&tree);
        assert_eq!(breaches.len(), 1, "{role:?}: {breaches:?}");
        assert!(breaches[0].contains("password"), "{breaches:?}");
    }
}

#[test]
fn the_rule_fails_on_the_hidden_words_in_a_kept_node() {
    for words in HIDDEN_WORDS {
        let tree = small_tree(&[1], vec![(1, named(Role::Paragraph, "invisible", words))]);
        let breaches = breaches_of_the_rule(&tree);
        assert_eq!(breaches.len(), 1, "{words:?}: {breaches:?}");
        assert!(breaches[0].contains("kept"), "{breaches:?}");
    }
}

#[test]
fn the_rule_fails_on_the_hidden_words_under_a_node_that_offers_text() {
    for words in HIDDEN_WORDS {
        let mut document = Node::new(Role::Document);
        document.set_children(vec![NodeId(2)]);
        let tree = small_tree(&[1], vec![(1, document), (2, text_run(words))]);
        assert!(
            tree.state()
                .node_by_tree_local_id(NodeId(1), TreeId::ROOT)
                .unwrap()
                .supports_text_ranges(),
            "the document should offer text"
        );
        let breaches = breaches_of_the_rule(&tree);
        assert!(
            breaches.iter().any(|line| line.contains("offers text")),
            "{words:?}: {breaches:?}"
        );
    }
}

#[test]
fn the_rule_lets_the_hidden_words_stay_in_a_run_nobody_is_offered() {
    // Servo leaves hidden text out of its tree. This holds the limit of the rule: a text run that
    // is passed over, below a group, is not offered to anybody.
    for words in HIDDEN_WORDS {
        let mut group = named(Role::Paragraph, "invisible", "");
        group.set_children(vec![NodeId(2)]);
        let tree = small_tree(&[1], vec![(1, group), (2, text_run(words))]);
        assert_eq!(breaches_of_the_rule(&tree), Vec::<String>::new());
    }
}

#[test]
fn a_difference_names_the_lines_that_differ() {
    let expected = "a\nb\nc\nd\ne\nf\ng\nh\n";
    assert_eq!(line_difference(expected, expected), "");
    let changed = "a\nb\nc\nD\ne\nf\ng\nh\n";
    assert_eq!(
        line_difference(expected, changed),
        "  ...\n  b\n  c\n- d\n+ D\n  e\n  f\n  ...\n"
    );
    assert_eq!(line_difference("a\nb\n", "a\nb\nc\n"), "  a\n  b\n+ c\n");
}

#[test]
fn comments_of_the_expected_file_are_not_compared() {
    assert_eq!(
        without_comments("# one\nline\n# two\nlast\n"),
        "line\nlast\n"
    );
}
