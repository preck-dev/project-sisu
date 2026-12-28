/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Size container queries: what layout tells the style system about the sizes of query
//! containers. See `docs/design/container-queries.md`.

use std::sync::atomic::Ordering;

use layout_api::{LayoutElement, LayoutNode};
use rustc_hash::FxHashSet;
use script::layout_dom::ServoLayoutNode;
use style::animation::{AnimationSetKey, AnimationState, DocumentAnimationSet};
use style::dom::{OpaqueNode, TElement};
use style::invalidation::element::restyle_hints::RestyleHint;
use style::selector_parser::{PseudoElement, RestyleDamage};

use crate::dom::NodeExt;
use crate::style_ext::ComputedValuesExt;

/// The most passes of style and layout that one reflow adds for query containers. Each
/// level of nested containers takes one pass, and each pass may lay out the whole page.
pub(crate) const MAX_PASSES: usize = 16;

/// Look at the query containers after a layout, the outer ones first. Each one whose size is
/// not the one that its descendants were styled with gets the new size, and its subtree is
/// marked to be styled again. What got its first style in this reflow (`reflow_number`) loses
/// it, so that the second style counts as the first: no transition starts from a style that
/// was never shown. A container is changed at most once for each reflow (it is
/// then in `updated`), so the passes of style and layout come to an end.
///
/// Returns whether anything must be styled again.
pub(crate) fn update_container_sizes(
    node: ServoLayoutNode<'_>,
    reflow_number: u32,
    animations: &DocumentAnimationSet,
    updated: &mut FxHashSet<OpaqueNode>,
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
    if *style_data.container_size.borrow() != size && updated.insert(node.opaque()) {
        *style_data.container_size.borrow_mut() = size;
        style_data
            .element_data
            .borrow_mut()
            .hint
            .insert(RestyleHint::restyle_subtree());
        mark_ancestors_dirty(node);
        for child in node.flat_tree_children() {
            forget_first_styles(child, reflow_number, animations);
        }
        // Inner containers wait until this subtree has its new style and layout.
        return true;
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

/// Drop the styles of the elements under `node` that had none before this reflow, and the
/// animations that those styles started.
fn forget_first_styles(
    node: ServoLayoutNode<'_>,
    reflow_number: u32,
    animations: &DocumentAnimationSet,
) {
    let Some(element) = node.as_element() else {
        return;
    };
    let Some(style_data) = element.style_data() else {
        return;
    };
    if style_data.first_styled_reflow.load(Ordering::Relaxed) == reflow_number {
        let mut data = style_data.element_data.borrow_mut();
        data.styles = Default::default();
        data.damage = RestyleDamage::reconstruct();
        data.hint.insert(RestyleHint::restyle_subtree());
        forget_first_animations(node.opaque(), animations);
    }
    for child in node.flat_tree_children() {
        forget_first_styles(child, reflow_number, animations);
    }
}

/// Remove, without canceling them, the animations of an element and of its `::before` and
/// `::after`: the page must not get an `animationcancel` for something that was never shown.
/// What is canceled already is from before this reflow (the element was taken out and put
/// back), and its event is still to be sent.
fn forget_first_animations(node: OpaqueNode, animations: &DocumentAnimationSet) {
    let mut sets = animations.sets.write();
    for pseudo_element in [
        None,
        Some(PseudoElement::Before),
        Some(PseudoElement::After),
    ] {
        let key = AnimationSetKey::new(node, pseudo_element);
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
