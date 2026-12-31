// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What a reader of the window's tree finds of the page, once the page is joined on (issue
//! #119, piece 5 of `docs/design/accessibility-route.md`, section 5.3).
//!
//! The window hands the system its own tree, with a node (`access::PAGE_GRAFT`) that the
//! engine's tree of the page hangs from, and then every tree the engine sends. [`Reader`] takes
//! the same updates in the same order as the system's adapter does, with AccessKit's own reader
//! of trees (`accesskit_consumer`, which every adapter is built on), and says what a screen
//! reader would find of the page: its headings, its links, where the keyboard is, and whether
//! anything has reached the tree that must not. The self-check of the window uses it on every
//! system, because only Windows has an adapter. It needs no window, so the tests need none.
//!
//! **The rule of issue #72** (`docs/checks.md`, "The page census") applies to what the window
//! shows as it does to the engine's tree: the characters of a password must not be in any node,
//! and the words of text that the page hides from everyone or from assistive tools must not be in
//! a node that a reader keeps, nor in or under a node that offers text. The engine leaves hidden
//! text out of its tree; the rule would still let it stand in a text run that the reader passes
//! over, which a platform is never given, as the census check does
//! (`components/servo/tests/accessibility_census.rs`). The words are those of the test page of
//! the self-check, `tests/pages/two.html`.

use accesskit::{NodeId, Role, TreeId, TreeUpdate};
use accesskit_consumer::{FilterResult, NodeRef, Tree, TreeChangeHandler, common_filter};

use crate::access::PAGE;
use crate::tree_gate::Gate;

/// The characters of the password on the test page. Compared without regard to case.
pub const PASSWORD: &str = "secret";

/// The words of the two paragraphs that the test page hides (`visibility: hidden` and
/// `aria-hidden`). Compared without regard to case.
pub const HIDDEN_WORDS: [&str; 2] = ["invisible", "hidden-aria"];

/// What must reach no node of any tree: the password and the hidden words.
pub const FORBIDDEN: [&str; 3] = [PASSWORD, HIDDEN_WORDS[0], HIDDEN_WORDS[1]];

/// A link found in the page's tree, with where it is, so that a request can be made of it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Link {
    pub name: String,
    pub tree: TreeId,
    pub node: NodeId,
}

/// What a reader finds of the page.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct PageFacts {
    /// The names of the headings, in the order of the page.
    pub headings: Vec<String>,
    /// The links, in the order of the page.
    pub links: Vec<Link>,
    /// How many nodes of the page a reader keeps.
    pub kept: usize,
    /// The node that has the keyboard, as `Role "name"`, if it is a node of the page.
    pub focused: Option<String>,
    /// The link that has the keyboard, if the keyboard is on one.
    pub focused_link: Option<Link>,
    /// Each breach of the rule of issue #72, in a sentence.
    pub breaches: Vec<String>,
}

struct NoChanges;

impl TreeChangeHandler for NoChanges {
    fn node_added(&mut self, _: &NodeRef) {}
    fn node_updated(&mut self, _: &NodeRef, _: &NodeRef) {}
    fn focus_moved(&mut self, _: Option<&NodeRef>, _: Option<&NodeRef>) {}
    fn node_removed(&mut self, _: &NodeRef) {}
}

/// AccessKit's reader of trees, fed what the window hands to the system's adapter.
pub struct Reader {
    tree: Tree,
    gate: Gate,
}

impl Reader {
    /// Starts with the window's own tree, as the adapter does.
    pub fn new(window: TreeUpdate) -> Reader {
        let mut gate = Gate::default();
        gate.admit(&window);
        Reader {
            tree: Tree::new(window, true),
            gate,
        }
    }

    /// Takes one more tree, the window's again or one of the page's. One that does not fit is
    /// left out, as the window does before its adapter. Says whether it was taken.
    pub fn apply(&mut self, update: TreeUpdate) -> bool {
        let fits = self.gate.admit(&update);
        if fits {
            self.tree.update_and_process_changes(update, &mut NoChanges);
        }
        fits
    }

    /// What there is of the page now.
    pub fn facts(&self) -> PageFacts {
        let state = self.tree.state();
        let mut facts = PageFacts::default();
        if let Some(page) = state.node_by_tree_local_id(PAGE, TreeId::ROOT) {
            for child in page.filtered_children(common_filter) {
                collect(&child, &mut facts);
            }
        }
        // The keyboard is on the page when the reader's focus is in a tree that is not the
        // window's own.
        if let Some(focus) = state.focus() {
            let (node, tree) = focus.locate();
            if tree != TreeId::ROOT {
                facts.focused = Some(describe(&focus));
                if focus.role() == Role::Link {
                    facts.focused_link = Some(Link {
                        name: focus.label().unwrap_or_default(),
                        tree,
                        node,
                    });
                }
            }
        }
        // The whole tree, window and page: the password in any node, the hidden words in the kept ones.
        breaches(state.root(), &mut facts.breaches);
        facts
    }
}

fn describe(node: &NodeRef) -> String {
    format!("{:?} {:?}", node.role(), node.label().unwrap_or_default())
}

fn collect(node: &NodeRef, facts: &mut PageFacts) {
    facts.kept += 1;
    match node.role() {
        Role::Heading => facts.headings.push(node.label().unwrap_or_default()),
        Role::Link => {
            let (id, tree) = node.locate();
            facts.links.push(Link {
                name: node.label().unwrap_or_default(),
                tree,
                node: id,
            });
        },
        _ => {},
    }
    for child in node.filtered_children(common_filter) {
        collect(&child, facts);
    }
}

/// Everything a node says that a platform could be given, in lower case: all its properties as
/// they are written in the debug form, the name and the value AccessKit works out for it.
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

fn breaches(node: NodeRef, found: &mut Vec<String>) {
    let says = what_a_node_says(&node);
    // The password: in any node. The hidden words: in a node that a reader keeps, and in a node
    // that offers text (whose text is that of everything below it). The rule does not reach into
    // a text run that is passed over, below a node that offers none.
    let kept = common_filter(&node) == FilterResult::Include;
    let words: &[&str] = if kept || node.supports_text_ranges() {
        &FORBIDDEN
    } else {
        &[PASSWORD]
    };
    for word in words {
        if says.contains(word) {
            found.push(format!("{:?} is in the node {}", word, describe(&node)));
        }
    }
    for child in node.children() {
        breaches(child, found);
    }
}

#[cfg(test)]
mod tests {
    use accesskit::{Node, TreeInfo};

    use super::*;
    use crate::access::{self, Layout, PageTree, State};

    /// The id of the page's tree, as the engine would make one.
    fn page_id() -> TreeId {
        TreeId(uuid_for(7))
    }

    fn uuid_for(number: u8) -> accesskit::Uuid {
        accesskit::Uuid::from_bytes([number; 16])
    }

    fn window(page: Option<PageTree>) -> TreeUpdate {
        access::build(
            &State {
                tabs: vec!["Page two".to_owned()],
                page_tree: page,
                ..State::default()
            },
            &Layout::default(),
        )
    }

    fn joined() -> Option<PageTree> {
        Some(PageTree {
            id: page_id(),
            sent: false,
            shown: true,
        })
    }

    /// A page's tree as Servo sends it: a root, a heading with its words, a link, a paragraph
    /// that has no words, and whatever else `extra` adds below the root.
    fn page(extra: Vec<(u64, Node)>, focus: u64) -> TreeUpdate {
        let mut root = Node::new(Role::RootWebArea);
        let mut heading = Node::new(Role::Heading);
        heading.set_label("A heading");
        heading.set_level(1);
        let mut link = Node::new(Role::Link);
        link.set_label("A link");
        link.set_url("file:///elsewhere.html");
        let paragraph = Node::new(Role::Paragraph);
        let mut children = vec![NodeId(2), NodeId(3), NodeId(4)];
        children.extend(extra.iter().map(|(id, _)| NodeId(*id)));
        root.set_children(children);
        let mut nodes = vec![
            (NodeId(1), root),
            (NodeId(2), heading),
            (NodeId(3), link),
            (NodeId(4), paragraph),
        ];
        nodes.extend(extra.into_iter().map(|(id, node)| (NodeId(id), node)));
        TreeUpdate {
            nodes,
            tree: Some(TreeInfo {
                root: NodeId(1),
                toolkit_name: None,
                toolkit_version: None,
            }),
            tree_id: page_id(),
            focus: NodeId(focus),
        }
    }

    fn reader_with(page: TreeUpdate) -> Reader {
        let mut reader = Reader::new(window(None));
        // The window's tree is made again with the page's id, as the window does when an
        // assistive tool asks, and the page's trees follow it.
        reader.apply(window(joined()));
        reader.apply(page);
        reader
    }

    #[test]
    fn the_reader_says_whether_it_took_an_update() {
        let mut reader = Reader::new(window(None));
        // No node holds the page's tree yet.
        assert!(!reader.apply(page(Vec::new(), 1)));
        assert!(reader.apply(window(joined())));
        assert!(reader.apply(page(Vec::new(), 1)));
    }

    #[test]
    fn a_page_that_is_not_joined_has_nothing_to_find() {
        let reader = Reader::new(window(None));
        let facts = reader.facts();
        assert_eq!(facts.headings, Vec::<String>::new());
        assert_eq!(facts.links, Vec::new());
        assert_eq!(facts.kept, 0);
        assert_eq!(facts.breaches, Vec::<String>::new());
    }

    #[test]
    fn the_headings_and_links_of_a_joined_page_are_found_with_where_they_are() {
        let reader = reader_with(page(Vec::new(), 1));
        let facts = reader.facts();
        assert_eq!(facts.headings, ["A heading"]);
        assert_eq!(
            facts.links,
            [Link {
                name: "A link".to_owned(),
                tree: page_id(),
                node: NodeId(3),
            }]
        );
        assert_eq!(facts.breaches, Vec::<String>::new());
        assert!(facts.kept >= 3, "{facts:?}");
    }

    #[test]
    fn the_keyboard_is_on_the_page_only_when_the_window_says_so() {
        // The window's own focus is on the window, so nothing of the page has the keyboard.
        let reader = reader_with(page(Vec::new(), 3));
        assert_eq!(reader.facts().focused, None);

        // With the page holding the keyboard, the window puts it on the node the page's tree
        // hangs from, and the link is what has it.
        let mut reader = reader_with(page(Vec::new(), 3));
        reader.apply(window(joined().map(|tree| PageTree { sent: true, ..tree })));
        let facts = reader.facts();
        assert_eq!(facts.focused.as_deref(), Some("Link \"A link\""));
        assert_eq!(facts.focused_link.map(|link| link.node), Some(NodeId(3)));
    }

    #[test]
    fn a_password_in_any_node_of_the_page_is_a_breach() {
        let mut field = Node::new(Role::PasswordInput);
        field.set_label("Password");
        field.set_value("secret");
        let reader = reader_with(page(vec![(5, field)], 1));
        let breaches = reader.facts().breaches;
        assert_eq!(breaches.len(), 1, "{breaches:?}");
        assert!(breaches[0].contains("secret"), "{breaches:?}");
    }

    #[test]
    fn hidden_words_in_a_kept_node_of_the_page_are_a_breach() {
        for words in ["Words that are invisible", "Words that are hidden-aria"] {
            let mut paragraph = Node::new(Role::Paragraph);
            paragraph.set_label(words);
            let reader = reader_with(page(vec![(5, paragraph)], 1));
            assert_eq!(reader.facts().breaches.len(), 1, "{words}");
        }
    }

    #[test]
    fn hidden_words_in_a_text_run_that_is_passed_over_are_not_a_breach_but_a_password_is() {
        // A text run below a group is passed over by a reader, and a platform is not given it.
        // Servo sends hidden text no longer, so this holds the limit of the rule only.
        for words in ["Words that are invisible", "Words that are hidden-aria"] {
            let mut run = Node::new(Role::TextRun);
            run.set_value(words);
            let reader = reader_with(page(vec![(5, run)], 1));
            assert_eq!(reader.facts().breaches, Vec::<String>::new(), "{words}");
        }
        let mut run = Node::new(Role::TextRun);
        run.set_value("secret");
        let reader = reader_with(page(vec![(5, run)], 1));
        assert_eq!(reader.facts().breaches.len(), 1);
    }

    #[test]
    fn the_window_s_own_nodes_hold_none_of_the_forbidden_words() {
        let reader = Reader::new(window(None));
        assert_eq!(reader.facts().breaches, Vec::<String>::new());
    }
}
