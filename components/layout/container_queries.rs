/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Size container queries: what layout tells the style system about the sizes of query
//! containers. See `docs/design/container-queries.md`.

use std::sync::atomic::Ordering;

use layout_api::{LayoutElement, LayoutNode};
use rustc_hash::FxHashMap;
use script::layout_dom::ServoLayoutNode;
use style::animation::{AnimationSetKey, AnimationState, DocumentAnimationSet};
use style::computed_value_flags::ComputedValueFlags;
use style::data::ElementStyles;
use style::dom::{OpaqueNode, TElement};
use style::invalidation::element::restyle_hints::RestyleHint;
use style::selector_parser::{PseudoElement, RestyleDamage};

use crate::dom::NodeExt;
use crate::style_ext::ComputedValuesExt;

/// The most passes of style and layout that one reflow adds for query containers. Each
/// level of nested containers takes one pass, and each pass may lay out the whole page.
pub(crate) const MAX_PASSES: usize = 16;

/// The most new sizes that one container gets in a reflow. A later sibling can change the
/// size of a container that was done before it, so one is not always enough. Containers that
/// size each other would go on for ever without a limit.
const MAX_SIZES_PER_CONTAINER: u8 = 4;

/// Look at the query containers after a layout, the outer ones first. Each one whose size is
/// not the one that its descendants were styled with gets the new size, and what that size
/// concerns under it is marked to be styled again (see `mark_dependents`). A container is
/// changed at most `MAX_SIZES_PER_CONTAINER` times for each reflow (counted in `updated`),
/// so the passes of style and layout come to an end.
///
/// Returns whether anything must be styled again.
pub(crate) fn update_container_sizes(
    node: ServoLayoutNode<'_>,
    reflow_number: u32,
    animations: &DocumentAnimationSet,
    updated: &mut FxHashMap<OpaqueNode, u8>,
) -> bool {
    let Some(element) = node.as_element() else {
        return false;
    };
    let Some(style_data) = element.style_data() else {
        return false;
    };
    let (display_none, contents, inline_size_container, horizontal) = {
        let data = style_data.element_data.borrow();
        let style = data.styles.primary();
        (
            data.styles.is_display_none(),
            style.get_box().display.is_contents(),
            style.has_inline_size_containment(),
            style.writing_mode.is_horizontal(),
        )
    };

    // Only containers for the inline size: `container-type: size` needs size containment in
    // both axes, which layout does not have yet. Tables and their internal boxes cannot be
    // contained, so their size is unknown to queries. An element that is no container, or has
    // no box, has no size: a size from before must not stay, or the element would not be
    // noticed when it becomes a container again with the same size.
    let is_container = !display_none && !contents && inline_size_container;
    let size = is_container
        .then(|| {
            node.with_fragments(|fragments| {
                fragments.iter().find_map(|fragment| {
                    let fragment = fragment.retrieve_box_fragment()?;
                    (!fragment.with_style().is_inline_box()).then(|| fragment.content_rect().size)
                })
            })
        })
        .flatten();
    let size = euclid::default::Size2D::new(
        size.filter(|_| horizontal).map(|size| size.width),
        size.filter(|_| !horizontal).map(|size| size.height),
    );
    if *style_data.container_size.borrow() != size && count_new_size(node.opaque(), updated) {
        *style_data.container_size.borrow_mut() = size;
        // The container itself too: its `::before` and `::after` ask it.
        if mark_dependents(node, reflow_number, animations, Ancestors::Unmarked) {
            mark_ancestors_dirty(node);
            // Inner containers wait until this subtree has its new style and layout.
            return true;
        }
        // Nothing under it is styled again, so what is inside can be looked at now.
    }
    if display_none {
        return false;
    }

    let mut changed = false;
    for child in node.flat_tree_children() {
        changed |= update_container_sizes(child, reflow_number, animations, updated);
    }
    changed
}

/// Count a new size for a container. Returns false if it has had as many as it may.
fn count_new_size(node: OpaqueNode, updated: &mut FxHashMap<OpaqueNode, u8>) -> bool {
    let count = updated.entry(node).or_insert(0);
    if *count == MAX_SIZES_PER_CONTAINER {
        return false;
    }
    *count += 1;
    true
}

/// Whether an element above, up to the container of the new size, is marked to be styled again.
#[derive(Clone, Copy, PartialEq)]
enum Ancestors {
    Unmarked,
    Marked,
}

/// Mark what a new size of a query container can change in `node` and under it: the elements
/// that a size query was asked about and those with container units. What inherits from them
/// follows in the style traversal. Of these and of what is under them, an element that got its
/// first style in this reflow (`reflow_number`) loses it, so that the second style counts as
/// the first: no transition starts from a style that was never shown. An element first styled
/// in this reflow loses its style too if it has animations (their keyframes may have container
/// units, and are only computed for a new animation), or if it can have a box whose style
/// leaves no flag (see `can_have_lazy_box`).
///
/// Returns whether anything was marked; the elements above it then have dirty descendants.
#[expect(unsafe_code)]
fn mark_dependents(
    node: ServoLayoutNode<'_>,
    reflow_number: u32,
    animations: &DocumentAnimationSet,
    ancestors: Ancestors,
) -> bool {
    let Some(element) = node.as_element() else {
        return false;
    };
    let Some(style_data) = element.style_data() else {
        return false;
    };

    let size_dependent = ComputedValueFlags::DEPENDS_ON_CONTAINER_SIZE_QUERY |
        ComputedValueFlags::USES_CONTAINER_UNITS;
    let first_styled = style_data.first_styled_reflow.load(Ordering::Relaxed) == reflow_number;
    let depends = {
        let data = style_data.element_data.borrow();
        data.styles.get_primary().is_some_and(|primary| {
            std::iter::once(primary)
                .chain(data.styles.pseudos.as_array().iter().flatten())
                .any(|style| style.flags.intersects(size_dependent))
        })
    } || (first_styled &&
        (has_animations(node.opaque(), animations) ||
            can_have_lazy_box(&style_data.element_data.borrow().styles)));

    let first_style = first_styled && (depends || ancestors == Ancestors::Marked);
    if first_style {
        let mut data = style_data.element_data.borrow_mut();
        data.styles = Default::default();
        data.damage = RestyleDamage::reconstruct();
        data.hint.insert(RestyleHint::restyle_subtree());
        forget_first_animations(node.opaque(), animations);
    } else if depends {
        style_data
            .element_data
            .borrow_mut()
            .hint
            .insert(RestyleHint::RESTYLE_SELF);
    }

    let marked = depends || first_style;
    let ancestors = if marked { Ancestors::Marked } else { ancestors };
    let mut marked_below = false;
    for child in node.flat_tree_children() {
        marked_below |= mark_dependents(child, reflow_number, animations, ancestors);
    }
    if marked_below {
        // Safety: this runs on the layout thread between two style traversals.
        unsafe { element.dangerous_style_element().set_dirty_descendants() };
    }
    marked || marked_below
}

/// Whether the element can have a box for a `::marker` or a `::backdrop`. Their styles are
/// computed when the box is built and leave no flag on the element, so a size query that they
/// ask is not seen: a list item (also as `::before` or `::after`), or an element in the top
/// layer.
fn can_have_lazy_box(styles: &ElementStyles) -> bool {
    styles.get_primary().is_some_and(|primary| {
        primary.in_top_layer() ||
            std::iter::once(primary)
                .chain(styles.pseudos.as_array().iter().flatten())
                .any(|style| style.get_box().display.is_list_item())
    })
}

/// The keys of the animations of an element and of its `::before` and `::after`.
fn animation_keys(node: OpaqueNode) -> [AnimationSetKey; 3] {
    [
        None,
        Some(PseudoElement::Before),
        Some(PseudoElement::After),
    ]
    .map(|pseudo_element| AnimationSetKey::new(node, pseudo_element))
}

fn has_animations(node: OpaqueNode, animations: &DocumentAnimationSet) -> bool {
    let sets = animations.sets.read();
    !sets.is_empty() &&
        animation_keys(node)
            .iter()
            .any(|key| sets.contains_key(key))
}

/// Remove, without canceling them, the animations of an element and of its `::before` and
/// `::after`: the page must not get an `animationcancel` for something that was never shown.
/// What is canceled already is from before this reflow (the element was taken out and put
/// back), and its event is still to be sent.
fn forget_first_animations(node: OpaqueNode, animations: &DocumentAnimationSet) {
    let mut sets = animations.sets.write();
    for key in animation_keys(node) {
        let Some(set) = sets.get_mut(&key) else {
            continue;
        };
        set.animations
            .retain(|animation| animation.state == AnimationState::Canceled);
        if set.is_empty() {
            sets.remove(&key);
        }
    }
}

#[expect(unsafe_code)]
fn mark_ancestors_dirty(node: ServoLayoutNode<'_>) {
    // Safety: this runs on the layout thread between two style traversals.
    let mut parent = unsafe { node.dangerous_flat_tree_parent() };
    while let Some(node) = parent {
        if let Some(element) = node.as_element() {
            unsafe { element.dangerous_style_element().set_dirty_descendants() };
        }
        parent = unsafe { node.dangerous_flat_tree_parent() };
    }
}
