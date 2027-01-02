// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What a site says about its scroll bars (issue #2985, `docs/design/ux/scroll-bars.md`):
//! `scrollbar-width`, and the older `::-webkit-scrollbar` that hides a bar.
//!
//! The style of the pseudo-element is lazy: a change in it changes nothing in the style of the
//! element, and so no damage tells of it. The style traversal therefore asks for it, of
//! elements that scroll and on pages that name it, and keeps which bars it hides.

use paint_api::display_list::{ScrollbarWidth, ScrollbarWidths};
use parking_lot::Mutex;
use rustc_hash::FxHashMap;
use style::dom::{OpaqueNode, TElement};
use style::properties::ComputedValues;
use style::selector_parser::PseudoElement;
use style::servo_arc::Arc as ServoArc;
use style::stylist::{CascadeData, RuleInclusion, Stylist};
use style::values::computed::{Overflow, Size};
use style::values::generics::ui::ScrollbarColor;
use style::values::specified::ui::ScrollbarWidth as StyleScrollbarWidth;

use crate::context::LayoutContext;

/// The bars of one element that `::-webkit-scrollbar` hides.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct HiddenBars {
    vertical: bool,
    horizontal: bool,
}

/// The elements of a document that hide a bar with `::-webkit-scrollbar`.
pub(crate) type HiddenBarsMap = Mutex<FxHashMap<OpaqueNode, HiddenBars>>;

/// Whether a style sheet of the document, outside shadow trees, names the pseudo-element.
pub(crate) fn document_names_webkit_scrollbar(stylist: &Stylist) -> bool {
    stylist.iter_origins().any(|(data, _)| names(data))
}

fn names(data: &CascadeData) -> bool {
    let pseudo = [PseudoElement::WebkitScrollbar];
    data.normal_rules(&pseudo).is_some() ||
        data.featureless_host_rules(&pseudo).is_some() ||
        data.slotted_rules(&pseudo).is_some()
}

/// Keep which bars of this element, which was just visited by styling, are hidden. Returns
/// whether that is another answer than before.
pub(crate) fn note_hidden_bars<E: TElement>(
    context: &LayoutContext,
    element: E,
    style: &ServoArc<ComputedValues>,
    is_root: bool,
) -> bool {
    let known = context.any_hidden_scroll_bars;
    let scrolls = |overflow| !matches!(overflow, Overflow::Visible | Overflow::Clip);
    let box_style = style.get_box();
    if !known && !is_root && !scrolls(box_style.overflow_x) && !scrolls(box_style.overflow_y) {
        return false;
    }

    let mut named = context.document_names_webkit_scrollbar;
    if !named {
        element.each_applicable_non_document_style_rule_data(|data, _| named |= names(data));
    }
    if !named && !known {
        return false;
    }

    let hidden = if named {
        hidden_bars(context, element, style)
    } else {
        HiddenBars::default()
    };
    let node = element.as_node().opaque();
    let mut map = context.hidden_scroll_bars.lock();
    let before = if hidden == HiddenBars::default() {
        map.remove(&node)
    } else {
        map.insert(node, hidden)
    };
    before.unwrap_or_default() != hidden
}

fn hidden_bars<E: TElement>(
    context: &LayoutContext,
    element: E,
    style: &ServoArc<ComputedValues>,
) -> HiddenBars {
    let shared = &context.style_context;
    let Some(pseudo_style) = shared.stylist.lazily_compute_pseudo_element_style(
        &shared.guards,
        element,
        &PseudoElement::WebkitScrollbar,
        RuleInclusion::All,
        style,
        /* is_probe = */ true,
        /* matching_func = */ None,
    ) else {
        return HiddenBars::default();
    };
    let none = pseudo_style.get_box().display.is_none();
    let is_zero = |size: &Size| matches!(size, Size::LengthPercentage(length) if length.0.is_definitely_zero());
    let position = pseudo_style.get_position();
    HiddenBars {
        // The width is that of the upright bar, the height that of the one that lies.
        vertical: none || is_zero(&position.width),
        horizontal: none || is_zero(&position.height),
    }
}

/// What the scroll node of an element with this style says about its bars.
pub(crate) fn scrollbar_widths(style: &ComputedValues, hidden: HiddenBars) -> ScrollbarWidths {
    let both = |width| ScrollbarWidths {
        vertical: width,
        horizontal: width,
    };
    match style.get_ui().scrollbar_width {
        StyleScrollbarWidth::Thin => both(ScrollbarWidth::Thin),
        StyleScrollbarWidth::None => both(ScrollbarWidth::None),
        // With a colour of its own the older pseudo-element does not count either.
        StyleScrollbarWidth::Auto
            if !matches!(
                *style.get_inherited_ui().scrollbar_color,
                ScrollbarColor::Auto
            ) =>
        {
            both(ScrollbarWidth::Auto)
        },
        StyleScrollbarWidth::Auto => {
            let width = |hidden| {
                if hidden {
                    ScrollbarWidth::None
                } else {
                    ScrollbarWidth::Auto
                }
            };
            ScrollbarWidths {
                vertical: width(hidden.vertical),
                horizontal: width(hidden.horizontal),
            }
        },
    }
}
