/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The set of animations for a document.

#![cfg_attr(crown, allow(crown::jscontext_first_arg))]

use std::cell::Cell;
use std::sync::Arc;
use std::time::Duration;

use cssparser::ToCss;
use embedder_traits::{AnimationState as AnimationsPresentState, UntrustedNodeAddress};
use js::context::NoGC;
use layout_api::AnimatingImages;
use libc::c_void;
use paint_api::ImageUpdate;
use parking_lot::RwLock;
use rustc_hash::FxHashMap;
use script_bindings::cell::DomRefCell;
use script_bindings::codegen::GenericBindings::WindowBinding::WindowMethods;
use script_bindings::domstring::TracedDOMString;
use script_bindings::refcounted::Trusted;
use serde::{Deserialize, Serialize};
use servo_base::id::PipelineId;
use servo_constellation_traits::ScriptToConstellationMessage;
use style::animation::{
    Animation, AnimationSetKey, AnimationState, DocumentAnimationSet, ElementAnimationSet,
    KeyframesIterationState, Transition,
};
use style::dom::OpaqueNode;
use style::selector_parser::PseudoElement;
use stylo_atoms::Atom;
use timers::TimerId;

use crate::dom::NodeFlags;
use crate::dom::animationevent::AnimationEvent;
use crate::dom::animations::eventorder::CompositeOrder;
use crate::dom::bindings::codegen::Bindings::AnimationEventBinding::AnimationEventInit;
use crate::dom::bindings::codegen::Bindings::EventBinding::EventInit;
use crate::dom::bindings::codegen::Bindings::TransitionEventBinding::TransitionEventInit;
use crate::dom::bindings::inheritance::Castable;
use crate::dom::bindings::num::Finite;
use crate::dom::bindings::root::{Dom, DomRoot};
use crate::dom::bindings::str::DOMString;
use crate::dom::bindings::trace::NoTrace;
use crate::dom::event::Event;
use crate::dom::node::{Node, NodeDamage, NodeTraits, from_untrusted_node_address};
use crate::dom::transitionevent::TransitionEvent;
use crate::dom::window::Window;
use crate::event_loop::script_thread::with_script_thread;

/// The set of animations for a document.
#[derive(Default, JSTraceable, MallocSizeOf)]
#[cfg_attr(crown, crown::unrooted_must_root_lint::must_root)]
pub(crate) struct AnimationManager {
    /// The map of nodes to their animation states.
    #[no_trace]
    sets: DocumentAnimationSet,

    /// The set of [`AnimatingImages`] which is used to communicate the addition
    /// and removal of animating images from layout.
    #[no_trace]
    #[conditional_malloc_size_of]
    animating_images: Arc<RwLock<AnimatingImages>>,

    /// Whether or not we have animations that are running.
    has_running_animations: Cell<bool>,

    /// Whether animations that script knows about need rendering updates.
    script_animations_present: Cell<bool>,

    /// A map of nodes with in-progress CSS transitions or pending events.
    rooted_animation_nodes: DomRefCell<FxHashMap<NoTrace<OpaqueNode>, Dom<Node>>>,

    /// A map of nodes with in-progress image animations. This is kept outside
    /// of [`Self::animating_images`] as that data structure is shared with layout.
    rooted_image_nodes: DomRefCell<FxHashMap<NoTrace<OpaqueNode>, Dom<Node>>>,

    /// A list of pending animation-related events.
    pending_events: DomRefCell<Vec<TransitionOrAnimationEvent>>,

    /// The timeline value at the last time all animations were marked dirty.
    /// This is used to prevent marking animations dirty when the timeline
    /// has not changed.
    timeline_value_at_last_dirty: Cell<f64>,

    /// The [`TimerId`] of the currently scheduled animated image update callback.
    #[no_trace]
    image_callback_timer_id: Cell<Option<TimerId>>,
}

impl AnimationManager {
    pub(crate) fn new() -> Self {
        AnimationManager {
            sets: Default::default(),
            animating_images: Default::default(),
            has_running_animations: Cell::new(false),
            script_animations_present: Cell::new(false),
            rooted_animation_nodes: Default::default(),
            rooted_image_nodes: Default::default(),
            pending_events: Default::default(),
            timeline_value_at_last_dirty: Cell::new(0.0),
            image_callback_timer_id: Default::default(),
        }
    }

    pub(crate) fn animating_images(&self) -> Arc<RwLock<AnimatingImages>> {
        self.animating_images.clone()
    }

    pub(crate) fn sets(&self) -> DocumentAnimationSet {
        self.sets.clone()
    }

    pub(crate) fn clear(&self) {
        self.sets.sets.write().clear();
        self.animating_images.write().node_to_state_map.clear();
        self.rooted_animation_nodes.borrow_mut().clear();
        self.rooted_image_nodes.borrow_mut().clear();
        self.pending_events.borrow_mut().clear();
    }

    // Mark the nodes whose animations or transitions may look different now as dirty, if
    // this hasn't been done since the specified `current_timeline_value`. Returns true if
    // the timeline has moved since then or false otherwise.
    pub(crate) fn mark_animating_nodes_as_dirty(
        &self,
        no_gc: &NoGC,
        current_timeline_value: f64,
    ) -> bool {
        if current_timeline_value <= self.timeline_value_at_last_dirty.get() {
            return false;
        }
        self.timeline_value_at_last_dirty
            .set(current_timeline_value);

        let sets = self.sets.sets.read();
        let rooted_nodes = self.rooted_animation_nodes.borrow();
        // Ended and paused animations stay in their sets, but their values only change
        // when something marks the set, so their nodes need no restyle at each tick.
        for node in sets
            .iter()
            .filter(|(_, set)| set.needs_animation_ticks() || set.dirty)
            .filter_map(|(key, _)| rooted_nodes.get(&NoTrace(key.node)))
        {
            node.dirty(no_gc, NodeDamage::Style);
        }

        true
    }

    pub(crate) fn update_for_new_timeline_value(&self, window: &Window, now: f64) {
        let pipeline_id = window.pipeline_id();
        let mut sets = self.sets.sets.write();

        for (key, set) in sets.iter_mut() {
            self.start_pending_animations(key, set, now, pipeline_id);

            // When necessary, iterate our running animations to the next iteration.
            if now > self.timeline_value_at_last_dirty.get() {
                for (index, animation) in set.animations.iter_mut().enumerate() {
                    if animation.iterate_if_necessary(now) {
                        self.add_animation_event(
                            key,
                            index,
                            animation,
                            TransitionOrAnimationEventType::AnimationIteration,
                            now,
                            pipeline_id,
                        );
                    }
                }
            }

            self.finish_running_animations(key, set, now, pipeline_id);
        }

        self.unroot_unused_nodes(&sets);
    }

    /// Cancel animations for the given node, if any exist.
    pub(crate) fn cancel_animations_for_node(&self, node: &Node) {
        if !node.get_flag(NodeFlags::HAS_EVER_ANIMATED) {
            return;
        }

        let opaque_node = node.to_opaque();
        let animation_keys = [
            AnimationSetKey::new_for_non_pseudo(opaque_node),
            AnimationSetKey::new_for_pseudo(opaque_node, PseudoElement::Before),
            AnimationSetKey::new_for_pseudo(opaque_node, PseudoElement::After),
        ];

        let mut animations = self.sets.sets.write();
        for key in animation_keys {
            if let Some(set) = animations.get_mut(&key) {
                set.cancel_all_animations();
            }
        }

        self.animating_images().write().remove(opaque_node);
        self.rooted_image_nodes
            .borrow_mut()
            .remove(&NoTrace(opaque_node));
    }

    /// This does five things:
    ///  - Cancel animations for any nodes that are no longer being rendered or delegating rendering.
    ///  - Process any new animations that were discovered after reflow.
    ///  - Collect pending events for any animations that changed state.
    ///  - Root any nodes with newly animating images
    ///  - Schedule an image update for newly animating images
    pub(crate) fn do_post_reflow_update(&self, window: &Window, now: f64) {
        let mut sets = self.sets.sets.write();
        {
            let rooted_nodes = self.rooted_animation_nodes.borrow();
            for (key, set) in sets.iter_mut() {
                if rooted_nodes
                    .get(&NoTrace(key.node))
                    .is_some_and(|node| !node.is_rendered_for_animations(key.pseudo_element))
                {
                    set.cancel_all_animations();
                }
            }
        }

        let pipeline_id = window.pipeline_id();
        self.root_newly_animating_dom_nodes(&sets);

        for (key, set) in sets.iter_mut() {
            self.tell_script_of_canceled(window, key, set, now);
            self.handle_canceled_animations(key, set, now, pipeline_id);
            self.handle_new_animations(key, set, now, pipeline_id);
        }

        // Remove empty states from our collection of states in order to free
        // up space as soon as we are no longer tracking any animations for
        // a node.
        sets.retain(|_, state| !state.is_empty());
        let have_running_animations = sets.values().any(|state| state.needs_animation_ticks());
        drop(sets);

        // After layout: a script animation without an end asks for updates only while its
        // target is shown, and a canceled CSS animation has to be told of.
        let document = window.Document();
        document.script_animations().update_presence(&document);

        self.update_running_animations_presence(window, have_running_animations);

        // Cancel animations for any images that are no longer rendering.
        self.rooted_image_nodes
            .borrow_mut()
            .retain(|opaque_node, node| {
                if node.is_being_rendered(None) {
                    return true;
                }
                self.animating_images.write().remove(opaque_node.0);
                false
            });

        if self.animating_images().write().clear_dirty() {
            self.root_nodes_with_newly_animating_images();
            self.maybe_schedule_image_animation_update(window, now);
        }
    }

    pub(crate) fn update_active_image_animation_frames(&self, window: &Window, now: f64) {
        if self.animating_images.read().is_empty() {
            return;
        }

        let updates = self
            .animating_images
            .write()
            .node_to_state_map
            .values_mut()
            .filter_map(|state| {
                if !state.update_frame_for_animation_timeline_value(now) {
                    return None;
                }

                let image = &state.image;
                let frame = image
                    .frame_data(state.active_frame)
                    .expect("No frame found")
                    .clone();
                if let Some(mut descriptor) =
                    image.webrender_image_descriptor_and_offset_for_frame()
                {
                    descriptor.offset = frame.byte_range.start as i32;
                    Some(ImageUpdate::UpdateImageForAnimation(
                        image.id.unwrap(),
                        descriptor,
                    ))
                } else {
                    error!("Doing normal image update which will be slow!");
                    None
                }
            })
            .collect();
        window
            .paint_api()
            .update_images(window.webview_id().into(), updates);

        self.maybe_schedule_image_animation_update(window, now);
    }

    fn root_nodes_with_newly_animating_images(&self) {
        let mut rooted_nodes = self.rooted_image_nodes.borrow_mut();
        for opaque_node in self.animating_images.read().node_to_state_map.keys() {
            root_node_and_mark_as_having_animated(&mut rooted_nodes, *opaque_node);
        }
    }

    fn maybe_schedule_image_animation_update(&self, window: &Window, now: f64) {
        with_script_thread(|script_thread| {
            if let Some(current_timer_id) = self.image_callback_timer_id.take() {
                self.image_callback_timer_id.set(None);
                script_thread.cancel_timer(current_timer_id);
            }

            if let Some(duration) = self.duration_to_next_image_animation_frame(now) {
                let trusted_window = Trusted::new(window);
                let timer_id = script_thread.schedule_timer(timers::TimerEventRequest {
                    callback: Box::new(move || {
                        let window = trusted_window.root();
                        window.Document().set_has_pending_animated_image_update();
                    }),
                    duration,
                });
                self.image_callback_timer_id.set(Some(timer_id));
            }
        })
    }

    fn duration_to_next_image_animation_frame(&self, now: f64) -> Option<Duration> {
        self.animating_images
            .read()
            .node_to_state_map
            .values()
            .filter_map(|state| state.duration_to_next_frame(now))
            .min()
    }

    fn update_running_animations_presence(&self, window: &Window, new_value: bool) {
        let had_running_animations = self.has_running_animations.get();
        if new_value == had_running_animations {
            return;
        }

        self.has_running_animations.set(new_value);
        self.handle_animation_presence_or_pending_events_change(window);
    }

    fn handle_animation_presence_or_pending_events_change(&self, window: &Window) {
        let has_running_animations =
            self.has_running_animations.get() || self.script_animations_present.get();
        let has_pending_events = !self.pending_events.borrow().is_empty();

        // Do not send the AnimationCallbacksAbsent state until all pending
        // animation events are delivered.
        let state = match has_running_animations || has_pending_events {
            true => AnimationsPresentState::AnimationsPresent,
            false => AnimationsPresentState::NoAnimationsPresent,
        };
        window.send_to_constellation(ScriptToConstellationMessage::ChangeRunningAnimationsState(
            state,
        ));
    }

    pub(crate) fn set_script_animations_present(&self, window: &Window, present: bool) {
        if self.script_animations_present.replace(present) != present {
            self.handle_animation_presence_or_pending_events_change(window);
        }
    }

    pub(crate) fn script_animations_present(&self) -> bool {
        self.script_animations_present.get()
    }

    /// Whether events wait for the next "update the rendering" to be sent.
    pub(crate) fn has_pending_events(&self) -> bool {
        !self.pending_events.borrow().is_empty()
    }

    /// The node that a CSS animation or transition is on.
    pub(crate) fn animating_node(&self, node: OpaqueNode) -> Option<DomRoot<Node>> {
        self.rooted_animation_nodes
            .borrow()
            .get(&NoTrace(node))
            .map(|node| DomRoot::from_ref(&**node))
    }

    pub(crate) fn running_animation_count(&self) -> usize {
        self.sets
            .sets
            .read()
            .values()
            .map(|state| state.running_animation_and_transition_count())
            .sum()
    }

    /// Walk through the list of pending animations and start all of the ones that
    /// have left the delay phase.
    fn start_pending_animations(
        &self,
        key: &AnimationSetKey,
        set: &mut ElementAnimationSet,
        now: f64,
        pipeline_id: PipelineId,
    ) {
        for (index, animation) in set.animations.iter_mut().enumerate() {
            if animation.state == AnimationState::Pending && animation.started_at <= now {
                animation.state = AnimationState::Running;
                self.add_animation_event(
                    key,
                    index,
                    animation,
                    TransitionOrAnimationEventType::AnimationStart,
                    now,
                    pipeline_id,
                );
            }
        }

        for transition in set.transitions.iter_mut() {
            if transition.state == AnimationState::Pending && transition.start_time <= now {
                transition.state = AnimationState::Running;
                self.add_transition_event(
                    key,
                    transition,
                    TransitionOrAnimationEventType::TransitionStart,
                    now,
                    pipeline_id,
                );
            }
        }
    }

    /// Walk through the list of running animations and remove all of the ones that
    /// have ended.
    fn finish_running_animations(
        &self,
        key: &AnimationSetKey,
        set: &mut ElementAnimationSet,
        now: f64,
        pipeline_id: PipelineId,
    ) {
        for (index, animation) in set.animations.iter_mut().enumerate() {
            if animation.state == AnimationState::Running && animation.has_ended(now) {
                animation.state = AnimationState::Finished;
                // One more restyle, for the values that it has after its end.
                set.dirty = true;
                self.add_animation_event(
                    key,
                    index,
                    animation,
                    TransitionOrAnimationEventType::AnimationEnd,
                    now,
                    pipeline_id,
                );
            }
        }

        for transition in set.transitions.iter_mut() {
            if transition.state == AnimationState::Running && transition.has_ended(now) {
                transition.state = AnimationState::Finished;
                set.dirty = true;
                self.add_transition_event(
                    key,
                    transition,
                    TransitionOrAnimationEventType::TransitionEnd,
                    now,
                    pipeline_id,
                );
            }
        }
    }

    /// `finish()` of a CSS transition: it ends now. The events of the phases that it goes
    /// through are sent with the next rendering update, as at a natural end.
    /// <https://drafts.csswg.org/css-transitions-2/#event-dispatch>
    pub(crate) fn finish_transition(
        &self,
        key: &AnimationSetKey,
        transition: &mut Transition,
        now: f64,
        pipeline_id: PipelineId,
    ) {
        if !matches!(
            transition.state,
            AnimationState::Pending | AnimationState::Running
        ) {
            return;
        }
        // The composite order is that of the time at which the transition was made, which the
        // new start time no longer tells.
        let order = CompositeOrder::of_transition(transition);
        let had_not_started = transition.state == AnimationState::Pending;
        // No event of `finish()` is due before the transition was made, or its
        // `transitionstart` would pass a `transitionrun` that still waits to be sent.
        let made = (transition.start_time - transition.delay).min(now);
        transition.start_time = now - transition.property_animation.duration;
        transition.state = AnimationState::Finished;

        let queued = self.pending_events.borrow().len();
        if had_not_started {
            self.add_transition_event(
                key,
                transition,
                TransitionOrAnimationEventType::TransitionStart,
                now,
                pipeline_id,
            );
        }
        self.add_transition_event(
            key,
            transition,
            TransitionOrAnimationEventType::TransitionEnd,
            now,
            pipeline_id,
        );
        for event in &mut self.pending_events.borrow_mut()[queued..] {
            event.scheduled_time = event.scheduled_time.max(made);
            event.order = order.clone();
            event.queued_by_finish = true;
        }
    }

    /// A transition that is canceled before the events of its `finish()` were sent was never
    /// seen to end: only `transitioncancel` is left to send.
    pub(crate) fn forget_unsent_finish(&self, key: &AnimationSetKey, property: &Atom) {
        self.pending_events.borrow_mut().retain(|event| {
            !event.queued_by_finish ||
                event.node != key.node ||
                event.pseudo_element != key.pseudo_element ||
                event.property_or_animation_name != *property
        });
    }

    fn tell_script_of_canceled(
        &self,
        window: &Window,
        key: &AnimationSetKey,
        set: &ElementAnimationSet,
        now: f64,
    ) {
        let Some(node) = self.animating_node(key.node) else {
            return;
        };
        let document = window.Document();
        let script_animations = document.script_animations();
        for transition in &set.transitions {
            if transition.state == AnimationState::Canceled {
                let name = Atom::from(&*transition.property_animation.property_id().name());
                let order = CompositeOrder::of_transition(transition);
                script_animations.css_canceled(&node, key.pseudo_element, &name, order, now);
            }
        }
        for (index, animation) in set.animations.iter().enumerate() {
            if animation.state == AnimationState::Canceled {
                let order = CompositeOrder::CssAnimation { index };
                let name = &animation.name;
                script_animations.css_canceled(&node, key.pseudo_element, name, order, now);
            }
        }
    }

    /// Queues the events of what a script has canceled on one element, or pseudo-element,
    /// and drops it from the set. The set stays, marked for a restyle.
    pub(crate) fn queue_canceled_events(&self, window: &Window, key: &AnimationSetKey) {
        let now = window.Document().current_animation_timeline_value();
        let mut sets = self.sets.sets.write();
        if let Some(set) = sets.get_mut(key) {
            self.tell_script_of_canceled(window, key, set, now);
            self.handle_canceled_animations(key, set, now, window.pipeline_id());
        }
    }

    /// Send events for canceled animations. Currently this only handles canceled
    /// transitions, but eventually this should handle canceled CSS animations as
    /// well.
    fn handle_canceled_animations(
        &self,
        key: &AnimationSetKey,
        set: &mut ElementAnimationSet,
        now: f64,
        pipeline_id: PipelineId,
    ) {
        for transition in &set.transitions {
            if transition.state == AnimationState::Canceled {
                self.add_transition_event(
                    key,
                    transition,
                    TransitionOrAnimationEventType::TransitionCancel,
                    now,
                    pipeline_id,
                );
            }
        }

        for (index, animation) in set.animations.iter().enumerate() {
            if animation.state == AnimationState::Canceled && !animation.canceled_after_end {
                self.add_animation_event(
                    key,
                    index,
                    animation,
                    TransitionOrAnimationEventType::AnimationCancel,
                    now,
                    pipeline_id,
                );
            }
        }

        set.clear_canceled_animations();
    }

    fn handle_new_animations(
        &self,
        key: &AnimationSetKey,
        set: &mut ElementAnimationSet,
        now: f64,
        pipeline_id: PipelineId,
    ) {
        for animation in set.animations.iter_mut() {
            animation.is_new = false;
        }

        for transition in set.transitions.iter_mut() {
            if transition.is_new {
                self.add_transition_event(
                    key,
                    transition,
                    TransitionOrAnimationEventType::TransitionRun,
                    now,
                    pipeline_id,
                );
                transition.is_new = false;
            }
        }
    }

    /// Ensure that all nodes with new animations are rooted. This should be called
    /// immediately after a restyle, to ensure that these addresses are still valid.
    fn root_newly_animating_dom_nodes(
        &self,
        sets: &style::FxHashMap<AnimationSetKey, ElementAnimationSet>,
    ) {
        let mut rooted_nodes = self.rooted_animation_nodes.borrow_mut();
        for (key, set) in sets.iter() {
            let opaque_node = key.node;
            if rooted_nodes.contains_key(&NoTrace(opaque_node)) {
                continue;
            }

            if set.animations.iter().any(|animation| animation.is_new) ||
                set.transitions.iter().any(|transition| transition.is_new)
            {
                root_node_and_mark_as_having_animated(&mut rooted_nodes, opaque_node);
            }
        }
    }

    // Unroot any nodes that we have rooted but are no longer tracking animations for.
    fn unroot_unused_nodes(&self, sets: &style::FxHashMap<AnimationSetKey, ElementAnimationSet>) {
        let pending_events = self.pending_events.borrow();
        let nodes: style::FxHashSet<OpaqueNode> = sets.keys().map(|key| key.node).collect();
        let pending_nodes: style::FxHashSet<OpaqueNode> =
            pending_events.iter().map(|event| event.node).collect();
        self.rooted_animation_nodes
            .borrow_mut()
            .retain(|node, _| nodes.contains(&node.0) || pending_nodes.contains(&node.0));
    }

    fn add_transition_event(
        &self,
        key: &AnimationSetKey,
        transition: &Transition,
        event_type: TransitionOrAnimationEventType,
        now: f64,
        pipeline_id: PipelineId,
    ) {
        // Calculate the `elapsed-time` property of the event and take the absolute
        // value to prevent -0 values.
        let elapsed_time = match event_type {
            TransitionOrAnimationEventType::TransitionRun |
            TransitionOrAnimationEventType::TransitionStart => transition
                .property_animation
                .duration
                .min((-transition.delay).max(0.)),
            TransitionOrAnimationEventType::TransitionEnd => transition.property_animation.duration,
            TransitionOrAnimationEventType::TransitionCancel => {
                (now - transition.start_time).max(0.)
            },
            _ => unreachable!(),
        }
        .abs();

        // <https://drafts.csswg.org/css-transitions-2/#event-dispatch>. A negative delay does
        // not put the start before the transition was made.
        let scheduled_time = match event_type {
            TransitionOrAnimationEventType::TransitionStart => {
                transition.start_time - transition.delay.min(0.)
            },
            TransitionOrAnimationEventType::TransitionEnd => {
                transition.start_time + transition.property_animation.duration
            },
            _ => now,
        }
        .min(now);

        self.pending_events
            .borrow_mut()
            .push(TransitionOrAnimationEvent {
                pipeline_id,
                event_type,
                scheduled_time,
                order: CompositeOrder::of_transition(transition),
                node: key.node,
                pseudo_element: key.pseudo_element,
                property_or_animation_name: transition
                    .property_animation
                    .property_id()
                    .name()
                    .into(),
                elapsed_time,
                queued_by_finish: false,
            });
    }

    fn add_animation_event(
        &self,
        key: &AnimationSetKey,
        index: usize,
        animation: &Animation,
        event_type: TransitionOrAnimationEventType,
        now: f64,
        pipeline_id: PipelineId,
    ) {
        let iteration_index = match animation.iteration_state {
            KeyframesIterationState::Finite(current, _) |
            KeyframesIterationState::Infinite(current) => current,
        };

        let active_duration = match animation.iteration_state {
            KeyframesIterationState::Finite(_, max) => max * animation.duration,
            KeyframesIterationState::Infinite(_) => f64::MAX,
        };

        // Calculate the `elapsed-time` property of the event and take the absolute
        // value to prevent -0 values.
        let elapsed_time = match event_type {
            TransitionOrAnimationEventType::AnimationStart => {
                (-animation.delay).max(0.).min(active_duration)
            },
            TransitionOrAnimationEventType::AnimationIteration => {
                iteration_index * animation.duration
            },
            TransitionOrAnimationEventType::AnimationEnd => {
                (iteration_index * animation.duration) + animation.current_iteration_duration()
            },
            TransitionOrAnimationEventType::AnimationCancel => {
                (iteration_index * animation.duration) + (now - animation.started_at).max(0.)
            },
            _ => unreachable!(),
        }
        .abs();

        // <https://drafts.csswg.org/css-animations-2/#event-dispatch>. `started_at` is the
        // start of the iteration that the animation is in.
        let scheduled_time = match event_type {
            TransitionOrAnimationEventType::AnimationStart => {
                animation.started_at -
                    iteration_index * animation.duration -
                    animation.delay.min(0.)
            },
            TransitionOrAnimationEventType::AnimationIteration => animation.started_at,
            TransitionOrAnimationEventType::AnimationEnd => {
                animation.started_at + animation.current_iteration_duration()
            },
            _ => now,
        }
        .min(now);

        self.pending_events
            .borrow_mut()
            .push(TransitionOrAnimationEvent {
                pipeline_id,
                event_type,
                scheduled_time,
                order: CompositeOrder::CssAnimation { index },
                node: key.node,
                pseudo_element: key.pseudo_element,
                property_or_animation_name: animation.name.clone(),
                elapsed_time,
                queued_by_finish: false,
            });
    }

    /// Empties the queue of the events of CSS animations and transitions, and roots their
    /// targets, so that sending one event cannot unroot the target of a later one.
    pub(crate) fn take_pending_events(&self, no_gc: &NoGC) -> Vec<DueCssEvent> {
        let events = std::mem::take(&mut *self.pending_events.safe_borrow_mut(no_gc));
        let rooted_nodes = self.rooted_animation_nodes.borrow();
        events
            .into_iter()
            .filter_map(|event| {
                let Some(node) = rooted_nodes.get(&NoTrace(event.node)) else {
                    warn!("Tried to send an event for an unrooted node");
                    return None;
                };
                let node = DomRoot::from_ref(&**node);
                Some(DueCssEvent { node, event })
            })
            .collect()
    }

    /// Sends one event of a CSS animation or transition to its element.
    pub(crate) fn send_event(&self, cx: &mut js::context::JSContext, due: DueCssEvent) {
        let DueCssEvent { node, event } = due;
        let event_atom = match event.event_type {
            TransitionOrAnimationEventType::AnimationEnd => atom!("animationend"),
            TransitionOrAnimationEventType::AnimationStart => atom!("animationstart"),
            TransitionOrAnimationEventType::AnimationCancel => atom!("animationcancel"),
            TransitionOrAnimationEventType::AnimationIteration => atom!("animationiteration"),
            TransitionOrAnimationEventType::TransitionCancel => atom!("transitioncancel"),
            TransitionOrAnimationEventType::TransitionEnd => atom!("transitionend"),
            TransitionOrAnimationEventType::TransitionRun => atom!("transitionrun"),
            TransitionOrAnimationEventType::TransitionStart => atom!("transitionstart"),
        };
        let parent = EventInit {
            bubbles: true,
            cancelable: false,
            composed: false,
        };

        let property_or_animation_name =
            TracedDOMString::from(event.property_or_animation_name).root();
        let pseudo_element = event
            .pseudo_element
            .map_or_else(DOMString::new, |pseudo_element| {
                DOMString::from(pseudo_element.to_css_string())
            });
        let elapsed_time = Finite::new(event.elapsed_time as f32).unwrap();
        let window = node.owner_window();

        if event.event_type.is_transition_event() {
            let event_init = TransitionEventInit {
                parent,
                propertyName: property_or_animation_name,
                elapsedTime: elapsed_time,
                pseudoElement: pseudo_element,
            };
            TransitionEvent::new(cx, &window, event_atom, &event_init)
                .upcast::<Event>()
                .fire(cx, node.upcast());
        } else {
            let event_init = AnimationEventInit {
                parent,
                animationName: property_or_animation_name,
                elapsedTime: elapsed_time,
                pseudoElement: pseudo_element,
            };
            AnimationEvent::new(cx, &window, event_atom, &event_init)
                .upcast::<Event>()
                .fire(cx, node.upcast());
        }
    }

    /// Called after the events of one rendering update have been sent.
    pub(crate) fn events_were_sent(&self, window: &Window) {
        if self.pending_events.borrow().is_empty() {
            self.handle_animation_presence_or_pending_events_change(window);
        }
    }
}

/// An event of a CSS animation or transition that is about to be sent, with its target.
pub(crate) struct DueCssEvent {
    pub(crate) node: DomRoot<Node>,
    pub(crate) event: TransitionOrAnimationEvent,
}

/// The type of transition event to trigger. These are defined by
/// CSS Transitions § 6.1 and CSS Animations § 4.2
#[derive(Clone, Debug, Deserialize, JSTraceable, MallocSizeOf, Serialize)]
pub(crate) enum TransitionOrAnimationEventType {
    /// "The transitionrun event occurs when a transition is created (i.e., when it
    /// is added to the set of running transitions)."
    TransitionRun,
    /// "The transitionstart event occurs when a transition’s delay phase ends."
    TransitionStart,
    /// "The transitionend event occurs at the completion of the transition. In the
    /// case where a transition is removed before completion, such as if the
    /// transition-property is removed, then the event will not fire."
    TransitionEnd,
    /// "The transitioncancel event occurs when a transition is canceled."
    TransitionCancel,
    /// "The animationstart event occurs at the start of the animation. If there is
    /// an animation-delay then this event will fire once the delay period has expired."
    AnimationStart,
    /// "The animationiteration event occurs at the end of each iteration of an
    /// animation, except when an animationend event would fire at the same time."
    AnimationIteration,
    /// "The animationend event occurs when the animation finishes"
    AnimationEnd,
    /// "The animationcancel event occurs when the animation stops running in a way
    /// that does not fire an animationend event..."
    AnimationCancel,
}

impl TransitionOrAnimationEventType {
    /// Whether or not this event is a transition-related event.
    pub(crate) fn is_transition_event(&self) -> bool {
        match *self {
            Self::TransitionRun |
            Self::TransitionEnd |
            Self::TransitionCancel |
            Self::TransitionStart => true,
            Self::AnimationEnd |
            Self::AnimationIteration |
            Self::AnimationStart |
            Self::AnimationCancel => false,
        }
    }
}

#[derive(Deserialize, JSTraceable, MallocSizeOf, Serialize)]
/// A transition or animation event.
pub(crate) struct TransitionOrAnimationEvent {
    /// The pipeline id of the layout task that sent this message.
    #[no_trace]
    pub(crate) pipeline_id: PipelineId,
    /// The type of transition event this should trigger.
    pub(crate) event_type: TransitionOrAnimationEventType,
    /// When it was due, in seconds of the document's timeline.
    pub(crate) scheduled_time: f64,
    /// The place of the animation or transition among those of its element.
    pub(crate) order: CompositeOrder,
    /// The address of the node which owns this transition.
    #[no_trace]
    pub(crate) node: OpaqueNode,
    /// The pseudo element for this transition or animation, if applicable.
    #[no_trace]
    pub(crate) pseudo_element: Option<PseudoElement>,
    /// The name of the property that is transitioning (in the case of a transition)
    /// or the name of the animation (in the case of an animation).
    #[no_trace]
    pub(crate) property_or_animation_name: Atom,
    /// The elapsed time property to send with this transition event.
    pub(crate) elapsed_time: f64,
    /// Whether `finish()` queued it, so that `cancel()` may still take it back.
    pub(crate) queued_by_finish: bool,
}

/// Inserts [opaque_node] into [rooted_nodes], if it isn't already present. This should be
/// called immediately after a restyle, to ensure that these addresses are still valid.
fn root_node_and_mark_as_having_animated(
    rooted_nodes: &mut FxHashMap<NoTrace<OpaqueNode>, Dom<Node>>,
    opaque_node: OpaqueNode,
) {
    #[expect(unsafe_code)]
    rooted_nodes.entry(NoTrace(opaque_node)).or_insert_with(|| {
        // SAFETY: This should be safe as this method is run directly after layout,
        // which should not remove any nodes.
        let address = UntrustedNodeAddress(opaque_node.0 as *const c_void);
        let node = unsafe { DomRoot::from_ref(&*from_untrusted_node_address(address)) };
        node.set_flag(NodeFlags::HAS_EVER_ANIMATED, true);
        node.as_traced()
    });
}
