/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The animations of a document that script knows about: the ones it made, the values they give
//! their targets, and the objects it got for CSS animations and transitions.

use std::cell::Cell;

use cssparser::ToCss;
use html5ever::local_name;
use js::context::JSContext;
use rustc_hash::{FxHashMap, FxHashSet};
use script_bindings::cell::DomRefCell;
use script_bindings::inheritance::Castable;
use script_bindings::num::Finite;
use script_bindings::str::DOMString;
use servo_arc::Arc as ServoArc;
use style::animation::{AnimationSetKey, AnimationState, KeyframesIterationState};
use style::logical_geometry::WritingMode;
use style::properties::animated_properties::AnimationValue;
use style::properties::{Importance, OwnedPropertyDeclarationId, PropertyDeclarationBlock};
use style::selector_parser::PseudoElement;
use style::values::computed::AnimationFillMode;
use stylo_atoms::Atom;

use crate::dom::animation::{Animation, CssSource};
use crate::dom::animationeffect::AnimationEffect;
use crate::dom::animationplaybackevent::AnimationPlaybackEvent;
use crate::dom::animations::eventorder::CompositeOrder;
use crate::dom::bindings::codegen::Bindings::AnimationBinding::AnimationPlayState;
use crate::dom::bindings::codegen::Bindings::AnimationEffectBinding::{
    FillMode, OptionalEffectTiming,
};
use crate::dom::bindings::codegen::Bindings::AnimationPlaybackEventBinding::AnimationPlaybackEventInit;
use crate::dom::bindings::codegen::Bindings::EventBinding::EventInit;
use crate::dom::bindings::codegen::UnionTypes::UnrestrictedDoubleOrString;
use crate::dom::bindings::root::{Dom, DomRoot};
use crate::dom::cssanimation::CSSAnimation;
use crate::dom::csstransition::CSSTransition;
use crate::dom::document::Document;
use crate::dom::element::Element;
use crate::dom::event::Event;
use crate::dom::keyframeeffect::KeyframeEffect;
use crate::dom::node::{Node, NodeDamage, NodeFlags, NodeTraits};

type Values = Vec<(OwnedPropertyDeclarationId, AnimationValue)>;

/// An element that script animations give values to.
#[derive(JSTraceable, MallocSizeOf)]
#[cfg_attr(crown, crown::unrooted_must_root_lint::must_root)]
struct Target {
    element: Dom<Element>,
    /// The values that the animated properties had before they were animated.
    #[no_trace]
    #[ignore_malloc_size_of = "stylo types"]
    base: Values,
    /// The values that the element has now.
    #[no_trace]
    #[ignore_malloc_size_of = "stylo types"]
    applied: Values,
}

#[derive(JSTraceable, MallocSizeOf)]
#[cfg_attr(crown, crown::unrooted_must_root_lint::must_root)]
struct PendingEvent {
    animation: Dom<Animation>,
    #[no_trace]
    name: Atom,
    current_time: Option<f64>,
    timeline_time: Option<f64>,
    /// When it is due, in seconds of the document's timeline. `None` if that is not known.
    scheduled_time: Option<f64>,
    order: CompositeOrder,
}

/// An event of an `Animation` object that is about to be sent.
pub(crate) struct DuePlaybackEvent {
    pub(crate) animation: DomRoot<Animation>,
    name: Atom,
    current_time: Option<f64>,
    timeline_time: Option<f64>,
    pub(crate) scheduled_time: Option<f64>,
    pub(crate) order: CompositeOrder,
}

/// A CSS object whose animation the style has dropped.
#[derive(JSTraceable, MallocSizeOf)]
#[cfg_attr(crown, crown::unrooted_must_root_lint::must_root)]
struct Canceled {
    animation: Dom<Animation>,
    /// The place that it had, which the style no longer knows.
    order: CompositeOrder,
    /// When, in seconds of the document's timeline.
    time: f64,
}

#[derive(Default, JSTraceable, MallocSizeOf)]
#[cfg_attr(crown, crown::unrooted_must_root_lint::must_root)]
pub(crate) struct ScriptAnimations {
    /// The animations that script made and that still run or give values, oldest first.
    tracked: DomRefCell<Vec<Dom<Animation>>>,
    /// The objects made for CSS animations and transitions.
    css: DomRefCell<Vec<Dom<Animation>>>,
    /// CSS objects whose animation the style dropped, to be told at the next update.
    canceled: DomRefCell<Vec<Canceled>>,
    targets: DomRefCell<Vec<Target>>,
    events: DomRefCell<Vec<PendingEvent>>,
    /// Whether the values of the targets have to be calculated again before the next layout.
    stale: Cell<bool>,
    applying: Cell<bool>,
}

impl ScriptAnimations {
    pub(crate) fn is_stale(&self) -> bool {
        self.stale.get() && !self.applying.get()
    }

    /// Whether another rendering update is needed.
    pub(crate) fn needs_ticks(&self) -> bool {
        !self.events.borrow().is_empty() ||
            !self.canceled.borrow().is_empty() ||
            self.tracked
                .borrow()
                .iter()
                .any(|animation| animation.needs_ticks())
    }

    pub(crate) fn clear(&self) {
        self.tracked.borrow_mut().clear();
        self.css.borrow_mut().clear();
        self.canceled.borrow_mut().clear();
        self.targets.borrow_mut().clear();
        self.events.borrow_mut().clear();
    }

    /// An animation or its effect has changed.
    ///
    /// Only the changed animation is asked whether it needs updates: asking all of them for
    /// every change costs the square of their number on a page that seeks many in one frame.
    /// If it was the last one that did, the next update or layout finds that out.
    pub(crate) fn note_change(&self, document: &Document, animation: &Animation) {
        if animation.css().is_none() {
            animation.unpark();
            if !animation.is_removed() && animation.play_state() != AnimationPlayState::Idle {
                self.track(animation);
            }
        }
        self.stale.set(true);
        // A document that has lost its window has no layout to ask.
        if !document.window_detached() &&
            (!self.events.borrow().is_empty() ||
                !self.canceled.borrow().is_empty() ||
                animation.needs_ticks())
        {
            document
                .animation_manager()
                .set_script_animations_present(document.window(), true);
        }
    }

    /// The timing or the keyframes of an effect have changed.
    pub(crate) fn note_effect_change(&self, document: &Document) {
        self.stale.set(true);
        self.update_presence(document);
    }

    /// Keep the animation in the list, at its place in the composite order.
    fn track(&self, animation: &Animation) {
        let mut tracked = self.tracked.borrow_mut();
        if let Err(place) =
            tracked.binary_search_by_key(&animation.sequence(), |other| other.sequence())
        {
            tracked.insert(place, Dom::from_ref(animation));
        }
    }

    /// The element that holds `animation` is in a tree again.
    pub(crate) fn take_back(&self, document: &Document, animation: &Animation) {
        animation.unpark();
        self.track(animation);
        // No layout may be asked for while the tree changes: the next update looks.
        self.stale.set(true);
        document
            .animation_manager()
            .set_script_animations_present(document.window(), true);
    }

    pub(crate) fn update_presence(&self, document: &Document) {
        // A document that has lost its window has no layout to ask.
        if document.window_detached() {
            return;
        }
        let needs_ticks = self.needs_ticks();
        document
            .animation_manager()
            .set_script_animations_present(document.window(), needs_ticks);
    }

    pub(crate) fn queue_event(
        &self,
        animation: &Animation,
        name: Atom,
        current_time: Option<f64>,
        timeline_time: Option<f64>,
        scheduled_time: Option<f64>,
        order: CompositeOrder,
    ) {
        self.events.borrow_mut().push(PendingEvent {
            animation: Dom::from_ref(animation),
            name,
            current_time,
            timeline_time,
            scheduled_time,
            order,
        });
    }

    /// The style system has canceled a CSS animation or transition.
    pub(crate) fn css_canceled(
        &self,
        node: &Node,
        pseudo_element: Option<PseudoElement>,
        name: &Atom,
        order: CompositeOrder,
        time: f64,
    ) {
        let is_transition = matches!(order, CompositeOrder::Transition { .. });
        self.css.borrow_mut().retain(|animation| {
            let matches = animation.css().is_some_and(|source| {
                *source.node == *node &&
                    source.pseudo_element == pseudo_element &&
                    source.name == *name &&
                    source.is_transition == is_transition
            });
            if matches {
                self.canceled.borrow_mut().push(Canceled {
                    animation: Dom::from_ref(animation),
                    order: order.clone(),
                    time,
                });
            }
            !matches
        });
    }

    /// The part of <https://drafts.csswg.org/web-animations-1/#update-animations-and-send-events>
    /// for these animations, before the events are sent.
    pub(crate) fn update(&self, cx: &mut JSContext, document: &Document) {
        let tracked: Vec<DomRoot<Animation>> = self
            .tracked
            .borrow()
            .iter()
            .chain(self.css.borrow().iter())
            .map(|animation| DomRoot::from_ref(&**animation))
            .collect();
        for animation in tracked {
            animation.run_pending_task(cx);
            animation.update_finished_state(cx, false, true);
        }
        self.tell_canceled(cx);
        self.remove_replaced(document);
        if !self.tracked.borrow().is_empty() || !self.targets.borrow().is_empty() {
            self.stale.set(true);
            self.apply(cx, document);
        }
    }

    /// Tells the CSS objects that the style has dropped.
    pub(crate) fn tell_canceled(&self, cx: &mut JSContext) {
        let canceled: Vec<(DomRoot<Animation>, CompositeOrder, f64)> = self
            .canceled
            .borrow_mut()
            .drain(..)
            .map(|canceled| {
                let animation = DomRoot::from_ref(&*canceled.animation);
                (animation, canceled.order, canceled.time)
            })
            .collect();
        for (animation, order, time) in canceled {
            animation.css_was_canceled(cx, order, time);
        }
    }

    /// An animation that was told to play or pause during this rendering update is ready at
    /// the time of this frame, not of the next one.
    ///
    /// <https://drafts.csswg.org/web-animations-1/#ready>
    pub(crate) fn run_pending_tasks(&self, cx: &mut JSContext, document: &Document) {
        let tracked: Vec<DomRoot<Animation>> = self
            .tracked
            .borrow()
            .iter()
            .map(|animation| DomRoot::from_ref(&**animation))
            .collect();
        for animation in tracked {
            animation.run_pending_task(cx);
        }
        self.update_presence(document);
    }

    /// <https://drafts.csswg.org/web-animations-1/#removing-replaced-animations>
    ///
    /// Without it, a page that starts an animation that fills on every scroll or pointer move
    /// would collect them without end. Each one that goes gets a `remove` event.
    fn remove_replaced(&self, document: &Document) {
        // Each element that has a replaceable animation, with all of those it has.
        let mut elements: FxHashMap<*const Element, (DomRoot<Element>, Vec<DomRoot<Animation>>)> =
            FxHashMap::default();
        for animation in self.tracked.borrow().iter() {
            if animation.is_replaceable() &&
                let Some(target) = animation
                    .effect()
                    .and_then(|effect| effect.element_target()) &&
                *target.owner_document() == *document
            {
                elements
                    .entry(&*target)
                    .or_insert_with(|| (target.clone(), vec![]))
                    .1
                    .push(DomRoot::from_ref(&**animation));
            }
        }
        let mut replaced: Vec<DomRoot<Animation>> = vec![];
        for (element, mut own) in elements.into_values() {
            // Those that the element holds count as well.
            own.extend(
                element
                    .parked_animations()
                    .into_iter()
                    .filter(|animation| animation.is_replaceable()),
            );
            if own.len() < 2 {
                continue;
            }
            own.sort_by_key(|animation| animation.sequence());
            let writing_mode = element
                .style_without_reflow()
                .map_or_else(WritingMode::horizontal_tb, |style| style.writing_mode);
            let mut covered: Vec<OwnedPropertyDeclarationId> = vec![];
            for animation in own.into_iter().rev() {
                let Some(effect) = animation.effect() else {
                    continue;
                };
                let properties = effect.properties(writing_mode);
                if !animation.is_persisted() &&
                    !properties.is_empty() &&
                    properties.iter().all(|property| covered.contains(property))
                {
                    animation.replace();
                    animation.unpark();
                    replaced.push(animation);
                    continue;
                }
                for property in properties {
                    if !covered.contains(&property) {
                        covered.push(property);
                    }
                }
            }
        }
        // The elements come in no order, and the events are told in that of the animations.
        replaced.sort_by_key(|animation| animation.sequence());
        for animation in &replaced {
            animation.queue_event_now(Atom::from("remove"), animation.current_time());
        }
        if !replaced.is_empty() {
            self.tracked
                .borrow_mut()
                .retain(|animation| !animation.is_removed());
        }
    }

    /// Point 4 of the review of pull request 769: an element that has left the document holds its
    /// animations itself, so that the two can be collected together.
    fn park_detached(&self, cx: &mut JSContext, document: &Document) {
        let detached: Vec<(DomRoot<Animation>, DomRoot<Element>)> = self
            .tracked
            .borrow()
            .iter()
            .filter_map(|animation| {
                let element = animation.element_to_park_on(document)?;
                Some((DomRoot::from_ref(&**animation), element))
            })
            .collect();
        if detached.is_empty() {
            return;
        }
        let mut parked: FxHashSet<*const Animation> = FxHashSet::default();
        let mut left: FxHashSet<*const Element> = FxHashSet::default();
        for (animation, element) in &detached {
            animation.park(element);
            parked.insert(&**animation);
            // The values are worked out anew when the element is back.
            element.set_script_animation_values(cx.no_gc(), None);
            left.insert(&**element);
        }
        self.tracked
            .borrow_mut()
            .retain(|animation| !parked.contains(&(&**animation as *const Animation)));
        self.targets
            .borrow_mut()
            .retain(|target| !left.contains(&(&*target.element as *const Element)));
    }

    /// Empties the queue of the events of the `Animation` objects.
    pub(crate) fn take_events(&self) -> Vec<DuePlaybackEvent> {
        std::mem::take(&mut *self.events.borrow_mut())
            .into_iter()
            .map(|event| DuePlaybackEvent {
                animation: DomRoot::from_ref(&*event.animation),
                name: event.name,
                current_time: event.current_time,
                timeline_time: event.timeline_time,
                scheduled_time: event.scheduled_time,
                order: event.order,
            })
            .collect()
    }

    /// Sends one event to its `Animation` object.
    pub(crate) fn send_event(
        &self,
        cx: &mut JSContext,
        document: &Document,
        event: DuePlaybackEvent,
    ) {
        let init = AnimationPlaybackEventInit {
            parent: EventInit::default(),
            currentTime: event.current_time.and_then(Finite::new),
            timelineTime: event.timeline_time.and_then(Finite::new),
        };
        AnimationPlaybackEvent::new(cx, document.window(), None, event.name, &init)
            .upcast::<Event>()
            .fire(cx, event.animation.upcast());
    }

    /// Called after the events of one rendering update have been sent.
    pub(crate) fn events_were_sent(&self, cx: &mut JSContext, document: &Document) {
        // Forget the animations that no longer run and give no values.
        self.tracked
            .borrow_mut()
            .retain(|animation| animation.needs_ticks() || animation.is_relevant());
        self.park_detached(cx, document);
        self.update_presence(document);
    }

    /// Give every target the values that its animations have now.
    pub(crate) fn apply(&self, cx: &mut JSContext, document: &Document) {
        if self.applying.replace(true) {
            return;
        }
        self.stale.set(false);
        // The keyframes are computed against the style of their target.
        document
            .window()
            .reflow_for_non_flushing_update_the_rendering_queries(cx);

        // One pass over the animations gives each target its own, so that the time grows with
        // their number and not with its square.
        let mut places: FxHashMap<*const Element, usize> = self
            .targets
            .borrow()
            .iter()
            .enumerate()
            .map(|(place, target)| (&*target.element as *const Element, place))
            .collect();
        let mut own: Vec<Vec<DomRoot<Animation>>> = vec![vec![]; places.len()];
        for animation in self.tracked.borrow().iter() {
            let Some(target) = animation
                .effect()
                .and_then(|effect| effect.element_target())
            else {
                continue;
            };
            let place = match places.get(&(&*target as *const Element)) {
                Some(&place) => place,
                // An element of another document only keeps an entry that it already has.
                None if *target.owner_document() != *document => continue,
                None => {
                    self.targets.borrow_mut().push(Target {
                        element: Dom::from_ref(&*target),
                        base: vec![],
                        applied: vec![],
                    });
                    places.insert(&*target, own.len());
                    own.push(vec![]);
                    own.len() - 1
                },
            };
            own[place].push(DomRoot::from_ref(&**animation));
        }

        for (place, animations) in own.iter().enumerate() {
            self.apply_to(cx, document, place, animations);
        }
        self.targets
            .borrow_mut()
            .retain(|target| !target.applied.is_empty());
        self.applying.set(false);
    }

    /// The values that `animations`, those of `element` in composite order, give it.
    fn values_for(
        &self,
        element: &Element,
        base: &mut Values,
        animations: &[DomRoot<Animation>],
    ) -> Option<Values> {
        let style = element.style_without_reflow()?;
        let mut values: Values = vec![];
        for animation in animations {
            if let Some(effect) = animation.effect() {
                let sample = effect
                    .timing()
                    .sample(animation.current_time(), animation.playback_rate() < 0.);
                if let Some(progress) = sample.progress {
                    effect.sample_keyframes(progress, &style, base, &mut values);
                }
            }
        }
        Some(values)
    }

    /// Give the target at `place` in the list the values of its animations.
    fn apply_to(
        &self,
        cx: &mut JSContext,
        document: &Document,
        place: usize,
        animations: &[DomRoot<Animation>],
    ) {
        let (element, mut base, applied) = {
            let target = &self.targets.borrow()[place];
            (
                DomRoot::from_ref(&*target.element),
                target.base.clone(),
                target.applied.clone(),
            )
        };
        // An element without a style (not rendered) keeps what it has.
        let Some(values) = self.values_for(&element, &mut base, animations) else {
            return;
        };
        base.retain(|(property, _)| values.iter().any(|(other, _)| other == property));

        if values != applied {
            let block = (!values.is_empty()).then(|| {
                ServoArc::new(
                    document
                        .style_shared_author_lock()
                        .wrap(block_from(&values)),
                )
            });
            element.set_script_animation_values(cx.no_gc(), block);
            let node = element.upcast::<Node>();
            node.set_flag(NodeFlags::HAS_EVER_ANIMATED, true);
            node.dirty(cx.no_gc(), NodeDamage::Style);
        }

        let target = &mut self.targets.borrow_mut()[place];
        target.base = base;
        target.applied = values;
    }

    /// <https://drafts.csswg.org/web-animations-1/#commit-computed-styles>
    pub(crate) fn commit_styles(
        &self,
        cx: &mut JSContext,
        document: &Document,
        animation: &Animation,
    ) -> Result<(), script_bindings::error::Error> {
        use script_bindings::error::Error;

        let Some(effect) = animation.effect() else {
            return Ok(());
        };
        if document.window_detached() {
            return Err(Error::InvalidState(Some(
                "The target of the animation is not rendered".into(),
            )));
        }
        let Some(element) = effect.element_target() else {
            if effect.has_pseudo_element() {
                return Err(Error::NoModificationAllowed(Some(
                    "A pseudo-element has no style attribute".into(),
                )));
            }
            return Ok(());
        };
        document
            .window()
            .reflow_for_non_flushing_update_the_rendering_queries(cx);
        let mut base = self
            .targets
            .borrow()
            .iter()
            .find(|target| *target.element == *element)
            .map(|target| target.base.clone())
            .unwrap_or_default();
        // Those of the element up to this one, and this one.
        let mut animations: Vec<DomRoot<Animation>> = self
            .tracked
            .borrow()
            .iter()
            .filter(|other| {
                other.sequence() < animation.sequence() &&
                    other
                        .effect()
                        .and_then(|effect| effect.element_target())
                        .is_some_and(|target| target == element)
            })
            .map(|other| DomRoot::from_ref(&**other))
            .collect();
        animations.push(DomRoot::from_ref(animation));
        let Some(values) = self.values_for(&element, &mut base, &animations) else {
            return Err(Error::InvalidState(Some(
                "The target of the animation is not rendered".into(),
            )));
        };

        let mut css_text = String::new();
        {
            let lock = document.style_shared_author_lock();
            let guard = lock.read();
            let mut block = element
                .style_attribute()
                .borrow()
                .as_ref()
                .map_or_else(PropertyDeclarationBlock::new, |block| {
                    block.read_with(&guard).clone()
                });
            for (_, value) in &values {
                block.push(value.uncompute(), Importance::Normal);
            }
            if block.to_css(&mut css_text).is_err() {
                return Ok(());
            }
        }
        element.set_string_attribute(cx, &local_name!("style"), css_text.into());
        Ok(())
    }

    /// The objects for the CSS transitions and animations of the document that are current or
    /// in effect, transitions first.
    fn css_animations(&self, cx: &mut JSContext, document: &Document) -> Vec<DomRoot<Animation>> {
        let manager = document.animation_manager();
        // In seconds: duration and delay, then the iteration count and whether it fills.
        type Times = (f64, f64, f64, FillMode);
        let mut found: Vec<(bool, AnimationSetKey, Atom, Times)> = vec![];
        for (key, set) in manager.sets().sets.read().iter() {
            for transition in &set.transitions {
                if !matches!(
                    transition.state,
                    AnimationState::Canceled | AnimationState::Finished
                ) {
                    let name = Atom::from(&*transition.property_animation.property_id().name());
                    let times = (
                        transition.property_animation.duration,
                        transition.delay,
                        1.,
                        FillMode::Backwards,
                    );
                    found.push((true, key.clone(), name, times));
                }
            }
            for animation in &set.animations {
                let fills = matches!(
                    animation.fill_mode,
                    AnimationFillMode::Forwards | AnimationFillMode::Both
                );
                if animation.state != AnimationState::Canceled &&
                    (animation.state != AnimationState::Finished || fills)
                {
                    let iterations = match animation.iteration_state {
                        KeyframesIterationState::Finite(_, max) => max,
                        KeyframesIterationState::Infinite(_) => f64::INFINITY,
                    };
                    let fill = match animation.fill_mode {
                        AnimationFillMode::None => FillMode::None,
                        AnimationFillMode::Forwards => FillMode::Forwards,
                        AnimationFillMode::Backwards => FillMode::Backwards,
                        AnimationFillMode::Both => FillMode::Both,
                    };
                    let times = (animation.duration, animation.delay, iterations, fill);
                    found.push((false, key.clone(), animation.name.clone(), times));
                }
            }
        }
        // The sets are in a hash map: give the same order every time.
        found.sort_by_key(|(is_transition, key, name, _)| {
            (!is_transition, key.node.0, name.to_string())
        });

        found
            .into_iter()
            .filter_map(
                |(is_transition, key, name, (duration, delay, iterations, fill))| {
                    let node = manager.animating_node(key.node)?;
                    let animation = self.css_animation(
                        cx,
                        document,
                        &node,
                        key.pseudo_element,
                        name,
                        is_transition,
                    );
                    if let Some(effect) = animation.effect() {
                        let mut timing = OptionalEffectTiming::empty();
                        timing.duration = Some(UnrestrictedDoubleOrString::UnrestrictedDouble(
                            duration * 1000.,
                        ));
                        timing.delay = Finite::new(delay * 1000.);
                        timing.iterations = Some(iterations);
                        timing.fill = Some(fill);
                        // The style system has checked these values.
                        let _ = effect
                            .upcast::<AnimationEffect>()
                            .update_the_timing_properties(&timing);
                    }
                    Some(animation)
                },
            )
            .collect()
    }

    #[cfg_attr(crown, expect(crown::unrooted_must_root))]
    fn css_animation(
        &self,
        cx: &mut JSContext,
        document: &Document,
        node: &Node,
        pseudo_element: Option<PseudoElement>,
        name: Atom,
        is_transition: bool,
    ) -> DomRoot<Animation> {
        let known = self
            .css
            .borrow()
            .iter()
            .find(|animation| {
                animation.css().is_some_and(|source| {
                    *source.node == *node &&
                        source.pseudo_element == pseudo_element &&
                        source.name == name &&
                        source.is_transition == is_transition
                })
            })
            .map(|animation| DomRoot::from_ref(&**animation));
        if let Some(animation) = known {
            return animation;
        }
        let effect = KeyframeEffect::for_css(
            cx,
            document.window(),
            node.downcast::<Element>(),
            pseudo_element.map(|pseudo| DOMString::from(pseudo.to_css_string())),
        );
        let source = CssSource {
            node: Dom::from_ref(node),
            pseudo_element,
            name,
            is_transition,
        };
        let animation: DomRoot<Animation> = if is_transition {
            DomRoot::upcast(CSSTransition::new(cx, document.window(), source))
        } else {
            DomRoot::upcast(CSSAnimation::new(cx, document.window(), source))
        };
        animation.set_the_timeline(Some(document.timeline().upcast()));
        animation.set_the_associated_effect(Some(effect.upcast()));
        self.css.borrow_mut().push(Dom::from_ref(&*animation));
        animation
    }

    /// The relevant animations of the document whose target passes `filter`, in the order of
    /// <https://drafts.csswg.org/web-animations-1/#animation-composite-order>.
    pub(crate) fn get_animations(
        &self,
        cx: &mut JSContext,
        document: &Document,
        filter: impl Fn(&Node, bool) -> bool,
        parked: Vec<DomRoot<Animation>>,
    ) -> Vec<DomRoot<Animation>> {
        // Bring the style up to date, so that new CSS animations and transitions are known.
        self.apply(cx, document);
        document
            .window()
            .reflow_for_non_flushing_update_the_rendering_queries(cx);

        let mut animations = self.css_animations(cx, document);
        animations.retain(|animation| {
            animation
                .css()
                .is_some_and(|source| filter(&source.node, source.pseudo_element.is_some()))
        });
        let mut scripted: Vec<DomRoot<Animation>> = self
            .tracked
            .borrow()
            .iter()
            .map(|animation| DomRoot::from_ref(&**animation))
            .chain(parked)
            .filter(|animation| {
                animation.is_relevant() &&
                    animation.effect().is_some_and(|effect| {
                        effect
                            .target_node()
                            .is_some_and(|node| filter(&node, effect.has_pseudo_element()))
                    })
            })
            .collect();
        scripted.sort_by_key(|animation| animation.sequence());
        animations.extend(scripted);
        animations
    }
}

fn block_from(values: &Values) -> PropertyDeclarationBlock {
    let mut block = PropertyDeclarationBlock::new();
    for (_, value) in values {
        block.push(value.uncompute(), Importance::Normal);
    }
    block
}
