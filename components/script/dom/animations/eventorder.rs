/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The order in which the events of animations are sent: those of the `Animation` objects and
//! those that CSS animations and transitions send to their elements, in one queue.
//! <https://drafts.csswg.org/web-animations-1/#update-animations-and-send-events>

use js::context::JSContext;
use rustc_hash::FxHashMap;
use script_bindings::inheritance::Castable;
use serde::{Deserialize, Serialize};
use style::animation::Transition;
use style::selector_parser::PseudoElement;
use stylo_atoms::Atom;

use crate::dom::bindings::codegen::Bindings::NodeBinding::NodeMethods;
use crate::dom::document::Document;
use crate::dom::document::animation_manager::DueCssEvent;
use crate::dom::document::script_animations::DuePlaybackEvent;
use crate::dom::iterators::ShadowIncluding;
use crate::dom::node::{Node, NodeTraits};
use crate::dom::shadowroot::ShadowRoot;

/// The place of an animation among those of its owning element, or among those of a script.
/// The order of the variants is that of the classes of
/// <https://drafts.csswg.org/web-animations-1/#animation-class>.
#[derive(Clone, Debug, Deserialize, JSTraceable, MallocSizeOf, Serialize)]
pub(crate) enum CompositeOrder {
    /// <https://drafts.csswg.org/css-transitions-2/#animation-composite-order>
    Transition {
        /// When it was made, in microseconds of the document's timeline: those of one change of
        /// style share it.
        generation: i64,
        #[no_trace]
        property: Atom,
    },
    /// <https://drafts.csswg.org/css-animations-2/#animation-composite-order>: the place in
    /// `animation-name`.
    CssAnimation { index: usize },
    /// The order of creation.
    Script { sequence: u64 },
}

impl CompositeOrder {
    pub(crate) fn of_transition(transition: &Transition) -> Self {
        Self::Transition {
            generation: microseconds(transition.start_time - transition.delay),
            property: transition.property_animation.property_id().name().into(),
        }
    }
}

/// Times are compared in microseconds, so that the rounding of sums does not part what is due
/// at the same time. The clocks count whole nanoseconds, and a sum is first taken back to
/// those: else a time on the edge between two microseconds, such as 1.2345675 s, could fall to
/// either side.
pub fn microseconds(seconds: f64) -> i64 {
    let nanoseconds = (seconds * 1_000_000_000.).round() as i64;
    (nanoseconds + 500).div_euclid(1_000)
}

/// An event that waits to be sent.
pub(crate) enum DueEvent {
    Css(DueCssEvent),
    Playback(DuePlaybackEvent),
}

#[derive(Eq, Ord, PartialEq, PartialOrd)]
struct SortKey {
    /// The scheduled event time. `None`, which is unresolved, comes first.
    time: Option<i64>,
    /// At equal times the events of the `Animation` objects come before those of the elements.
    /// The specification does not say it; `update-and-send-events.html` expects it.
    for_element: bool,
    class: u8,
    /// See [`TreePositions::of`].
    owner: (bool, Vec<usize>),
    pseudo_element: u8,
    generation: i64,
    property: String,
    index: u64,
}

impl SortKey {
    fn new(event: &DueEvent, positions: &mut TreePositions) -> SortKey {
        let (time, for_element, owner, order) = match event {
            DueEvent::Css(event) => (
                Some(event.event.scheduled_time),
                true,
                Some((&*event.node, event.event.pseudo_element)),
                &event.event.order,
            ),
            DueEvent::Playback(event) => (
                event.scheduled_time,
                false,
                event
                    .animation
                    .css()
                    .map(|source| (&*source.node, source.pseudo_element)),
                &event.order,
            ),
        };
        let mut key = SortKey {
            time: time.map(microseconds),
            for_element,
            class: 0,
            owner: (false, vec![]),
            pseudo_element: 0,
            generation: 0,
            property: String::new(),
            index: 0,
        };
        match order {
            CompositeOrder::Transition {
                generation,
                property,
            } => {
                key.generation = *generation;
                key.property = property.to_string();
            },
            CompositeOrder::CssAnimation { index } => {
                key.class = 1;
                key.index = *index as u64;
            },
            CompositeOrder::Script { sequence } => {
                key.class = 2;
                key.index = *sequence;
                // Only CSS animations and transitions are sorted by their owning element.
                return key;
            },
        }
        if let Some((node, pseudo_element)) = owner {
            key.owner = positions.of(node);
            key.pseudo_element = match pseudo_element {
                None => 0,
                Some(PseudoElement::Before) => 2,
                Some(PseudoElement::After) => 3,
                Some(_) => 1,
            };
        }
        key
    }
}

/// The places of nodes in the shadow-including tree order of a document.
struct TreePositions<'a> {
    document: &'a Document,
    /// The place of each child below its parent, counted from 1. A shadow root is at 0, before
    /// the children of its host.
    children: FxHashMap<*const Node, usize>,
}

impl TreePositions<'_> {
    /// Nodes in the tree come first, by the places of their ancestors and of themselves. Nodes
    /// that have left it have no order: they are only kept apart.
    fn of(&mut self, node: &Node) -> (bool, Vec<usize>) {
        if !node.is_connected() || *node.owner_document() != *self.document {
            return (true, vec![node as *const Node as usize]);
        }
        let mut path = vec![];
        for ancestor in node.inclusive_ancestors(ShadowIncluding::Yes) {
            if ancestor.is::<ShadowRoot>() {
                path.push(0);
            } else if let Some(parent) = ancestor.GetParentNode() {
                // All children of a parent at once: many siblings often have events together.
                if !self.children.contains_key(&(&*ancestor as *const Node)) {
                    for (index, child) in parent.children().enumerate() {
                        self.children.insert(&*child, index + 1);
                    }
                }
                path.push(self.children[&(&*ancestor as *const Node)]);
            }
        }
        path.reverse();
        (false, path)
    }
}

/// Steps 4 to 7 of "update animations and send events".
pub(crate) fn send_animation_events(cx: &mut JSContext, document: &Document) {
    let manager = document.animation_manager();
    let script = document.script_animations();

    // Both queues are emptied before the first event is sent, so that what a listener causes
    // waits for the next rendering update.
    let mut events: Vec<DueEvent> = manager
        .take_pending_events(cx.no_gc())
        .into_iter()
        .map(DueEvent::Css)
        .chain(script.take_events().into_iter().map(DueEvent::Playback))
        .collect();
    let sent_css_events = events.iter().any(|event| matches!(event, DueEvent::Css(_)));

    let mut positions = TreePositions {
        document,
        children: FxHashMap::default(),
    };
    events.sort_by_cached_key(|event| SortKey::new(event, &mut positions));

    for event in events {
        match event {
            DueEvent::Css(event) => manager.send_event(cx, event),
            DueEvent::Playback(event) => script.send_event(cx, document, event),
        }
    }

    if sent_css_events {
        manager.events_were_sent(document.window());
    }
    script.events_were_sent(cx, document);
}
