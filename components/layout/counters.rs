/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! CSS counters: <https://drafts.csswg.org/css-lists/#auto-numbering>.
//!
//! The value of a counter depends on everything before it in the document, and boxes are
//! made in parallel and only for what changed. So the values are found in a walk of their own,
//! after styling and before the box tree is made. Each element keeps the values that its own
//! markers and generated content show. An element whose values change gets new boxes.

use layout_api::{LayoutElement, LayoutNode, PseudoElementChain};
use rustc_hash::FxHashMap;
use script::layout_dom::ServoLayoutNode;
use servo_arc::Arc as ServoArc;
use smallvec::{SmallVec, smallvec};
use style::Atom;
use style::data::ElementStyles;
use style::dom::NodeInfo;
use style::properties::ComputedValues;
use style::selector_parser::PseudoElement;
use style::values::generics::counters::{Content, ContentItem};

use crate::context::LayoutContext;
use crate::dom::NodeExt;
use crate::dom_traversal::NodeAndStyleInfo;
use crate::style_ext::{Display, DisplayGeneratingBox, DisplayInside};

/// The values of one counter, the outermost first.
pub(crate) type CounterInstances = SmallVec<[i32; 1]>;

/// What one element or pseudo-element shows: for a `::marker` with `content: normal` the value
/// of `list-item`, otherwise one entry for each `counter()` and `counters()` of its `content`.
pub(crate) type ShownCounters = (PseudoElementChain, Vec<CounterInstances>);

fn is_list_item(display: Display) -> bool {
    matches!(
        display,
        Display::GeneratingBox(DisplayGeneratingBox::OutsideInside {
            inside: DisplayInside::Flow { is_list_item: true } |
                DisplayInside::FlowRoot { is_list_item: true },
            ..
        })
    )
}

fn shows_counters(style: &ComputedValues) -> bool {
    match &style.get_counters().content {
        Content::Items(items) => items
            .items
            .iter()
            .any(|item| matches!(item, ContentItem::Counter(..) | ContentItem::Counters(..))),
        _ => false,
    }
}

/// Whether this element may show a counter, so that the walk is needed at all.
pub(crate) fn may_show_counters(styles: &ElementStyles) -> bool {
    let shows = |style: &ComputedValues| {
        shows_counters(style) || is_list_item(Display::from(style.get_box().display))
    };
    styles.get_primary().is_some_and(|style| shows(style)) ||
        [PseudoElement::Before, PseudoElement::After]
            .iter()
            .filter_map(|pseudo| styles.pseudos.get(pseudo))
            .any(|style| shows(style))
}

/// Whether a new style of an element may change the values of counters.
pub(crate) fn counters_may_differ(old: &ElementStyles, new: &ElementStyles) -> bool {
    let differ = |old: Option<&ServoArc<ComputedValues>>,
                  new: Option<&ServoArc<ComputedValues>>| {
        let (old, new) = match (old, new) {
            (None, None) => return false,
            (Some(old), Some(new)) => (old, new),
            _ => return true,
        };
        if ServoArc::ptr_eq(old, new) {
            return false;
        }
        let (old_counters, new_counters) = (old.get_counters(), new.get_counters());
        old.get_box().display != new.get_box().display ||
            old_counters.content != new_counters.content ||
            old_counters.counter_reset != new_counters.counter_reset ||
            old_counters.counter_increment != new_counters.counter_increment ||
            old_counters.counter_set != new_counters.counter_set
    };
    differ(old.primary.as_ref(), new.primary.as_ref()) ||
        [PseudoElement::Before, PseudoElement::After]
            .iter()
            .any(|pseudo| differ(old.pseudos.get(pseudo), new.pseudos.get(pseudo)))
}

struct Instance {
    /// How deep in the tree the element is that made this counter.
    depth: usize,
    value: i32,
    reversed: bool,
    /// Whether the element that made this counter is not left yet.
    open: bool,
    /// Whether no `counter-reset` made this counter, but its first use.
    implicit: bool,
}

struct CounterWalk<'a, 'b, 'dom> {
    context: &'a LayoutContext<'b>,
    list_item: Atom,
    counters: FxHashMap<Atom, SmallVec<[Instance; 2]>>,
    /// The names of the counters in `counters`, in the order in which they were made.
    made: Vec<(usize, Atom)>,
    changed: Vec<ServoLayoutNode<'dom>>,
    /// How many `ol`, `ul` and `menu` elements the walk is inside of.
    open_lists: usize,
    /// Also report the elements whose values are the same: their styles of counting changed.
    all: bool,
}

/// Find the values of all counters below `root`. Returns the elements whose values changed,
/// or with `all` every element that shows one.
pub(crate) fn resolve_counters<'dom>(
    context: &LayoutContext,
    root: ServoLayoutNode<'dom>,
    all: bool,
) -> Vec<ServoLayoutNode<'dom>> {
    let mut walk = CounterWalk {
        context,
        list_item: Atom::from("list-item"),
        counters: Default::default(),
        made: Vec::new(),
        changed: Vec::new(),
        open_lists: 0,
        all,
    };
    walk.element(root, 0);
    walk.changed
}

impl<'dom> CounterWalk<'_, '_, 'dom> {
    fn element(&mut self, node: ServoLayoutNode<'dom>, depth: usize) {
        let style = node.style(&self.context.style_context);
        let display = Display::from(style.get_box().display);
        let info = NodeAndStyleInfo::new(node, style);
        let mut shown = SmallVec::<[ShownCounters; 1]>::new();

        // An element without a box of its own does not end the reach of the counters made
        // below it: its children count as its siblings do.
        let child_depth = match display {
            Display::None => return,
            // <https://drafts.csswg.org/css-lists/#counters-without-boxes>
            Display::Contents => depth,
            Display::GeneratingBox(_) => {
                if self.open_lists == 0 && is_list_item(display) && is_html(node, &["li"]) {
                    self.start_list_of_parent(depth);
                }
                self.apply(&info, is_list_item(display), depth);
                if is_list_item(display) {
                    self.marker(&info, depth + 1, &mut shown);
                }
                depth + 1
            },
        };
        let is_list = is_html(node, &["ol", "ul", "menu"]);
        self.open_lists += usize::from(is_list);

        self.pseudo_element(&info, PseudoElement::Before, child_depth, &mut shown);
        for child in node.flat_tree_children() {
            if child.is_element() {
                self.element(child, child_depth);
            }
        }
        self.pseudo_element(&info, PseudoElement::After, child_depth, &mut shown);
        self.open_lists -= usize::from(is_list);
        if child_depth > depth {
            self.leave(child_depth);
            self.close_list_item(depth);
        }

        let shows = !shown.is_empty();
        if node.set_shown_counters(shown) || (self.all && shows) {
            self.changed.push(node);
        }
    }

    fn pseudo_element(
        &mut self,
        info: &NodeAndStyleInfo<'dom>,
        pseudo_element: PseudoElement,
        depth: usize,
        shown: &mut SmallVec<[ShownCounters; 1]>,
    ) {
        let Some(pseudo_info) = info.with_pseudo_element(self.context, pseudo_element) else {
            return;
        };
        if pseudo_info.style.ineffective_content_property() {
            return;
        }
        let display = Display::from(pseudo_info.style.get_box().display);
        match display {
            Display::None => return,
            Display::Contents => {},
            Display::GeneratingBox(_) => {
                self.apply(&pseudo_info, is_list_item(display), depth);
                if is_list_item(display) {
                    self.marker(&pseudo_info, depth + 1, shown);
                }
            },
        }
        self.content(&pseudo_info, depth, shown);
        self.leave(depth + 1);
        self.close_list_item(depth);
    }

    fn marker(
        &mut self,
        info: &NodeAndStyleInfo<'dom>,
        depth: usize,
        shown: &mut SmallVec<[ShownCounters; 1]>,
    ) {
        let Some(marker) = info
            .node
            .as_element()
            .and_then(|element| element.with_pseudo(PseudoElement::Marker))
        else {
            return;
        };
        // The style of `::marker` is computed anew at each call, so that of an element is
        // kept until styling visits the element again.
        let style = || marker.style(&self.context.style_context);
        let style = if info.node.pseudo_element_chain().primary.is_none() {
            info.node.kept_marker_style(style)
        } else {
            style()
        };
        let marker_info = NodeAndStyleInfo {
            node: marker.as_node(),
            style,
        };
        match marker_info.style.get_counters().content {
            Content::Items(_) => self.content(&marker_info, depth, shown),
            Content::Normal => {
                let value = self.values(&self.list_item.clone(), depth);
                shown.push((marker_info.pseudo_element_chain(), vec![value]));
            },
            Content::None => {},
        }
    }

    fn content(
        &mut self,
        info: &NodeAndStyleInfo<'dom>,
        depth: usize,
        shown: &mut SmallVec<[ShownCounters; 1]>,
    ) {
        let Content::Items(items) = &info.style.get_counters().content else {
            return;
        };
        let values: Vec<_> = items
            .items
            .iter()
            .filter_map(|item| match item {
                ContentItem::Counter(name, _) | ContentItem::Counters(name, ..) => {
                    Some(self.values(&name.0, depth))
                },
                _ => None,
            })
            .collect();
        if !values.is_empty() {
            shown.push((info.pseudo_element_chain(), values));
        }
    }

    /// `counter-reset`, `counter-increment` and `counter-set`, in this order.
    /// <https://drafts.csswg.org/css-lists/#creating-counters>
    fn apply(&mut self, info: &NodeAndStyleInfo<'dom>, list_item: bool, depth: usize) {
        let counters = info.style.get_counters();

        for pair in counters.counter_reset.iter() {
            let mut value = pair.value;
            if pair.is_reversed && value == i32::MIN {
                value = self.initial_value_of_reversed(info.node, &pair.name.0);
            }
            self.make(&pair.name.0, depth, value, pair.is_reversed);
        }

        // <https://drafts.csswg.org/css-lists/#list-item-counter>
        if list_item &&
            !counters
                .counter_increment
                .iter()
                .any(|pair| pair.name.0 == self.list_item)
        {
            let name = self.list_item.clone();
            let instance = self.instance(&name, depth);
            instance.value = instance
                .value
                .saturating_add(if instance.reversed { -1 } else { 1 });
        }
        for pair in counters.counter_increment.iter() {
            let instance = self.instance(&pair.name.0, depth);
            instance.value = instance.value.saturating_add(pair.value);
        }

        for pair in counters.counter_set.iter() {
            self.instance(&pair.name.0, depth).value = pair.value;
        }
    }

    /// An `li` outside of any list belongs to its parent: one in another parent than the
    /// item before starts anew, as in Chromium.
    /// <https://html.spec.whatwg.org/multipage/#list-owner>
    fn start_list_of_parent(&mut self, depth: usize) {
        let outer = self
            .counters
            .get(&self.list_item)
            .and_then(|instances| instances.last())
            .is_some_and(|instance| instance.implicit && instance.depth < depth);
        if outer {
            let name = self.list_item.clone();
            self.make(&name, depth, 0, false);
            self.instance(&name, depth).implicit = true;
        }
    }

    fn make(&mut self, name: &Atom, depth: usize, value: i32, reversed: bool) {
        let instances = self.counters.entry(name.clone()).or_default();
        let instance = Instance {
            depth,
            value,
            reversed,
            open: true,
            implicit: false,
        };
        match instances.last_mut() {
            // A sibling made this counter: this one takes its place.
            Some(last) if last.depth == depth => *last = instance,
            _ => {
                instances.push(instance);
                self.made.push((depth, name.clone()));
            },
        }
    }

    /// The innermost counter of this name, which is made if there is none.
    fn instance(&mut self, name: &Atom, depth: usize) -> &mut Instance {
        if self.counters.get(name).is_none_or(|list| list.is_empty()) {
            self.make(name, depth, 0, false);
            if let Some(instance) = self.counters.get_mut(name).and_then(|list| list.last_mut()) {
                instance.implicit = true;
            }
        }
        self.counters
            .get_mut(name)
            .and_then(|list| list.last_mut())
            .expect("The counter was just made")
    }

    fn values(&mut self, name: &Atom, depth: usize) -> CounterInstances {
        self.instance(name, depth);
        self.counters[name]
            .iter()
            .map(|instance| instance.value)
            .collect()
    }

    /// Drop the counters that were made at `depth`: nothing after this can see them.
    fn leave(&mut self, depth: usize) {
        while self.made.last().is_some_and(|(made, _)| *made >= depth) {
            let Some((_, name)) = self.made.pop() else {
                break;
            };
            if let Some(instances) = self.counters.get_mut(&name) {
                instances.pop();
            }
        }
    }

    /// The element or pseudo-element at `depth` is left. A `list-item` counter that it made
    /// does not reach its siblings where an ancestor has one, so that a list directly inside
    /// a list leaves the numbers of the outer list alone, as in Firefox and Chromium.
    fn close_list_item(&mut self, depth: usize) {
        let Some(instances) = self.counters.get_mut(&self.list_item) else {
            return;
        };
        let Some((last, outer)) = instances.split_last_mut() else {
            return;
        };
        if last.depth != depth {
            return;
        }
        last.open = false;
        if !outer.iter().any(|instance| instance.open) {
            return;
        }
        instances.pop();
        if let Some(index) = self
            .made
            .iter()
            .rposition(|(made, name)| *made == depth && *name == self.list_item)
        {
            self.made.remove(index);
        }
    }

    /// `reversed()` without a number, as `<ol reversed>` has it: counting down by the increments
    /// below `node` must end at the last of them, or meet the first value that is set.
    /// <https://drafts.csswg.org/css-lists/#instantiating-counters>
    fn initial_value_of_reversed(&self, node: ServoLayoutNode<'dom>, name: &Atom) -> i32 {
        /// `sum` holds the increments so far and the last one that was not zero. Returns the
        /// value of the first `counter-set`, which ends the walk.
        fn count(
            walk: &CounterWalk,
            style: &ComputedValues,
            name: &Atom,
            sum: &mut (i32, i32),
        ) -> Option<i32> {
            let counters = style.get_counters();
            let mut increments = counters
                .counter_increment
                .iter()
                .filter(|pair| pair.name.0 == *name)
                .map(|pair| pair.value)
                .peekable();
            let increment = if increments.peek().is_some() {
                increments.fold(0, i32::saturating_add)
            } else if *name == walk.list_item &&
                is_list_item(Display::from(style.get_box().display))
            {
                -1
            } else {
                0
            };
            if increment != 0 {
                sum.1 = increment;
            }
            if let Some(pair) = counters
                .counter_set
                .iter()
                .find(|pair| pair.name.0 == *name)
            {
                return Some(pair.value);
            }
            sum.0 = sum.0.saturating_add(increment);
            None
        }

        /// Whether an element with this style has a counter of this name of its own.
        fn resets(style: &ComputedValues, name: &Atom) -> bool {
            style
                .get_counters()
                .counter_reset
                .iter()
                .any(|pair| pair.name.0 == *name)
        }

        fn pseudo<'dom>(
            walk: &CounterWalk<'_, '_, 'dom>,
            info: &NodeAndStyleInfo<'dom>,
            pseudo_element: PseudoElement,
            name: &Atom,
            sum: &mut (i32, i32),
        ) -> Option<i32> {
            let info = info.with_pseudo_element(walk.context, pseudo_element)?;
            if info.style.ineffective_content_property() ||
                matches!(
                    Display::from(info.style.get_box().display),
                    Display::None | Display::Contents
                ) ||
                resets(&info.style, name)
            {
                return None;
            }
            count(walk, &info.style, name, sum)
        }

        /// What `node` has inside: its `::before`, its children and its `::after`.
        fn add<'dom>(
            walk: &CounterWalk<'_, '_, 'dom>,
            node: ServoLayoutNode<'dom>,
            name: &Atom,
            sum: &mut (i32, i32),
        ) -> Option<i32> {
            let info = NodeAndStyleInfo::new(node, node.style(&walk.context.style_context));
            if let Some(value) = pseudo(walk, &info, PseudoElement::Before, name, sum) {
                return Some(value);
            }
            for child in node.flat_tree_children() {
                if !child.is_element() {
                    continue;
                }
                let style = child.style(&walk.context.style_context);
                let display = Display::from(style.get_box().display);
                if display == Display::None {
                    continue;
                }
                if display != Display::Contents {
                    // A list inside counts by itself.
                    if resets(&style, name) {
                        continue;
                    }
                    if let Some(value) = count(walk, &style, name, sum) {
                        return Some(value);
                    }
                }
                if let Some(value) = add(walk, child, name, sum) {
                    return Some(value);
                }
            }
            pseudo(walk, &info, PseudoElement::After, name, sum)
        }

        let mut sum = (0, 0);
        let set = add(self, node, name, &mut sum).unwrap_or(0);
        set.saturating_sub(sum.0.saturating_add(sum.1))
    }
}

fn is_html(node: ServoLayoutNode, names: &[&str]) -> bool {
    node.as_html_element()
        .is_some_and(|element| names.contains(&&**element.local_name()))
}

/// The values for an element that was not walked.
pub(crate) fn no_counter_values() -> CounterInstances {
    smallvec![0]
}
