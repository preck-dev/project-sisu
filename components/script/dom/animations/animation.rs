/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! An animation: one that a script made, or the view a script has of a CSS animation or
//! transition. The times are in milliseconds.

use std::cell::Cell;
use std::sync::atomic::{AtomicU64, Ordering};

use dom_struct::dom_struct;
use js::context::JSContext;
use js::rust::HandleObject;
use script_bindings::cell::DomRefCell;
use script_bindings::codegen::GenericBindings::DocumentBinding::DocumentMethods;
use script_bindings::codegen::GenericBindings::WindowBinding::WindowMethods;
use script_bindings::error::{Error, ErrorResult};
use script_bindings::inheritance::Castable;
use script_bindings::num::Finite;
use script_bindings::reflector::reflect_dom_object_with_proto;
use script_bindings::root::DomRoot;
use script_bindings::str::DOMString;
use style::animation::{AnimationSetKey, AnimationState, KeyframesIterationState};
use style::selector_parser::PseudoElement;
use style::values::computed::AnimationFillMode;
use stylo_atoms::Atom;

use crate::dom::animationeffect::AnimationEffect;
use crate::dom::animations::eventorder::CompositeOrder;
use crate::dom::bindings::codegen::Bindings::AnimationBinding::{
    AnimationMethods, AnimationPlayState, AnimationReplaceState,
};
use crate::dom::bindings::codegen::Bindings::AnimationTimelineBinding::AnimationTimelineMethods;
use crate::dom::bindings::reflector::DomGlobal;
use crate::dom::bindings::root::{Dom, MutNullableDom};
use crate::dom::element::Element;
use crate::dom::eventtarget::EventTarget;
use crate::dom::globalscope::GlobalScope;
use crate::dom::node::{Node, NodeDamage, NodeTraits};
use crate::dom::promise::{Promise, RootedPromise, TracedPromise};
use crate::dom::types::{AnimationTimeline, Document, KeyframeEffect};
use crate::dom::window::Window;
use crate::realms::enter_auto_realm;
use crate::runtime::job_queue::MicrotaskRunnable;

/// The CSS animation or transition that an [`Animation`] stands for.
#[derive(JSTraceable, MallocSizeOf)]
#[cfg_attr(crown, crown::unrooted_must_root_lint::must_root)]
pub(crate) struct CssSource {
    pub(crate) node: Dom<Node>,
    #[no_trace]
    pub(crate) pseudo_element: Option<PseudoElement>,
    /// The name of the animation, or of the property that transitions.
    #[no_trace]
    pub(crate) name: Atom,
    pub(crate) is_transition: bool,
}

/// Where a CSS animation or transition stands.
pub(crate) struct CssStatus {
    pub(crate) current_time: f64,
    pub(crate) paused: bool,
    pub(crate) finished: bool,
    pub(crate) fills_forwards: bool,
    pub(crate) pending: bool,
    /// When it reaches or reached its end, in seconds of the document's timeline.
    pub(crate) end: f64,
}

#[derive(Clone, Copy, JSTraceable, MallocSizeOf, PartialEq)]
enum PendingTask {
    None,
    Play,
    Pause,
}

enum CssChange {
    Play,
    Pause,
    Finish,
    Cancel,
}

/// The finish notification of an animation that a script has moved to its end. It waits for a
/// microtask, so that a script that moves the animation back at once is not told of an end.
#[derive(JSTraceable, MallocSizeOf)]
#[cfg_attr(crown, expect(crown::unrooted_must_root))]
struct FinishNotificationMicrotask {
    animation: Dom<Animation>,
}

impl MicrotaskRunnable for FinishNotificationMicrotask {
    fn handler(&self, cx: &mut JSContext) {
        let mut realm = enter_auto_realm(cx, &*self.animation);
        self.animation.finish_if_still_finished(&mut realm);
    }
}

static NEXT_SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// <https://drafts.csswg.org/web-animations-1/#animation>
#[dom_struct]
pub(crate) struct Animation {
    event_target: EventTarget,

    /// <https://drafts.csswg.org/web-animations-1/#timeline>
    timeline: MutNullableDom<AnimationTimeline>,

    /// <https://drafts.csswg.org/web-animations-1/#animation-associated-effect>
    associated_effect: MutNullableDom<AnimationEffect>,

    css: Option<CssSource>,
    id: DomRefCell<DOMString>,
    start_time: Cell<Option<f64>>,
    hold_time: Cell<Option<f64>>,
    previous_current_time: Cell<Option<f64>>,
    playback_rate: Cell<f64>,
    pending: Cell<PendingTask>,
    /// Whether the finish event has been queued since the animation last was unfinished.
    finish_notified: Cell<bool>,
    /// <https://drafts.csswg.org/web-animations-1/#replace-state>
    replace_state: Cell<AnimationReplaceState>,
    /// The place of the animation in the composite order: the order of creation.
    sequence: u64,
    /// The composite order of a CSS object while `finish()` changes its times.
    order_before_finish: DomRefCell<Option<CompositeOrder>>,
    /// The element that holds the animation while the document does not.
    parked_on: MutNullableDom<Element>,
    finished_promise: DomRefCell<Option<TracedPromise>>,
    ready_promise: DomRefCell<Option<TracedPromise>>,
}

impl Animation {
    #[cfg_attr(crown, expect(crown::unrooted_must_root))]
    pub(crate) fn new_inherited(css: Option<CssSource>) -> Self {
        Self {
            event_target: EventTarget::new_inherited(),
            timeline: Default::default(),
            associated_effect: Default::default(),
            css,
            id: Default::default(),
            start_time: Default::default(),
            hold_time: Default::default(),
            previous_current_time: Default::default(),
            playback_rate: Cell::new(1.),
            pending: Cell::new(PendingTask::None),
            finish_notified: Default::default(),
            replace_state: Cell::new(AnimationReplaceState::Active),
            sequence: NEXT_SEQUENCE.fetch_add(1, Ordering::Relaxed),
            order_before_finish: Default::default(),
            parked_on: Default::default(),
            finished_promise: Default::default(),
            ready_promise: Default::default(),
        }
    }

    fn new_with_proto(
        cx: &mut JSContext,
        global: &GlobalScope,
        proto: Option<HandleObject>,
    ) -> DomRoot<Self> {
        reflect_dom_object_with_proto(cx, Box::new(Self::new_inherited(None)), global, proto)
    }

    pub(crate) fn document(&self) -> DomRoot<Document> {
        self.global().as_window().Document()
    }

    pub(crate) fn css(&self) -> Option<&CssSource> {
        self.css.as_ref()
    }

    pub(crate) fn effect(&self) -> Option<DomRoot<KeyframeEffect>> {
        self.associated_effect.get().and_then(DomRoot::downcast)
    }

    pub(crate) fn set_id(&self, id: DOMString) {
        *self.id.borrow_mut() = id;
    }

    /// <https://drafts.csswg.org/web-animations-1/#animation-set-the-timeline-of-an-animation>
    pub(crate) fn set_the_timeline(&self, timeline: Option<&AnimationTimeline>) {
        self.timeline.set(timeline);
    }

    /// <https://drafts.csswg.org/web-animations-1/#animation-set-the-associated-effect-of-an-animation>
    pub(crate) fn set_the_associated_effect(&self, effect: Option<&AnimationEffect>) {
        if let Some(old) = self.effect() {
            old.set_animation(None);
        }
        self.associated_effect.set(effect);
        if let Some(new) = self.effect() {
            new.set_animation(Some(self));
        }
    }

    fn timeline_time(&self) -> Option<f64> {
        self.timeline
            .get()
            .and_then(|timeline| timeline.GetCurrentTime())
            .map(|time| *time)
    }

    fn end_time(&self) -> f64 {
        self.associated_effect
            .get()
            .map_or(0., |effect| effect.timing().end_time())
    }

    /// <https://drafts.csswg.org/web-animations-1/#animation-current-time>
    pub(crate) fn current_time(&self) -> Option<f64> {
        if self.css.is_some() {
            return self.css_status().map(|status| status.current_time);
        }
        if let Some(hold_time) = self.hold_time.get() {
            return Some(hold_time);
        }
        Some((self.timeline_time()? - self.start_time.get()?) * self.playback_rate.get())
    }

    pub(crate) fn playback_rate(&self) -> f64 {
        self.playback_rate.get()
    }

    /// <https://drafts.csswg.org/web-animations-1/#play-states>
    pub(crate) fn play_state(&self) -> AnimationPlayState {
        if self.css.is_some() {
            return match self.css_status() {
                None => AnimationPlayState::Idle,
                Some(status) if status.finished => AnimationPlayState::Finished,
                Some(status) if status.paused => AnimationPlayState::Paused,
                Some(_) => AnimationPlayState::Running,
            };
        }
        let current_time = self.current_time();
        let start_time = self.start_time.get();
        let pending = self.pending.get();
        let rate = self.playback_rate.get();
        if current_time.is_none() && start_time.is_none() && pending == PendingTask::None {
            AnimationPlayState::Idle
        } else if pending == PendingTask::Pause ||
            (start_time.is_none() && pending != PendingTask::Play)
        {
            AnimationPlayState::Paused
        } else if current_time
            .is_some_and(|time| (rate > 0. && time >= self.end_time()) || (rate < 0. && time <= 0.))
        {
            AnimationPlayState::Finished
        } else {
            AnimationPlayState::Running
        }
    }

    /// Whether the animation has to be looked at again on the next rendering update. One without
    /// an end only has to be while its target is shown.
    pub(crate) fn needs_ticks(&self) -> bool {
        self.ticks_until_done() || (self.is_moving() && self.target_is_rendered())
    }

    /// Whether rendering updates take the animation to a promise or an event, shown or not.
    fn ticks_until_done(&self) -> bool {
        // Without a time, no rendering update can do anything for it.
        if self.timeline_time().is_none() {
            return false;
        }
        self.pending.get() != PendingTask::None ||
            (self.is_moving() && (self.playback_rate.get() < 0. || self.end_time().is_finite()))
    }

    fn is_moving(&self) -> bool {
        self.play_state() == AnimationPlayState::Running &&
            self.timeline_time().is_some() &&
            self.playback_rate.get() != 0.
    }

    fn target_is_rendered(&self) -> bool {
        self.effect()
            .and_then(|effect| effect.element_target())
            .is_some_and(|target| {
                let node = target.upcast::<Node>();
                node.is_connected() && node.is_rendered_for_animations(None)
            })
    }

    pub(crate) fn sequence(&self) -> u64 {
        self.sequence
    }

    pub(crate) fn is_removed(&self) -> bool {
        self.replace_state.get() == AnimationReplaceState::Removed
    }

    pub(crate) fn is_persisted(&self) -> bool {
        self.replace_state.get() == AnimationReplaceState::Persisted
    }

    /// <https://drafts.csswg.org/web-animations-1/#removing-replaced-animations>: whether a later
    /// animation may take this one's place.
    pub(crate) fn is_replaceable(&self) -> bool {
        self.css.is_none() &&
            !self.is_removed() &&
            self.pending.get() == PendingTask::None &&
            self.play_state() == AnimationPlayState::Finished &&
            self.effect().is_some_and(|effect| {
                effect
                    .timing()
                    .sample(self.current_time(), self.playback_rate.get() < 0.)
                    .progress
                    .is_some()
            })
    }

    /// Another animation covers every property of this one.
    pub(crate) fn replace(&self) {
        self.replace_state.set(AnimationReplaceState::Removed);
    }

    /// The element whose animations the document may let go, so that both can be collected: the
    /// target, once it has left the document and nothing is left to tell.
    pub(crate) fn element_to_park_on(&self, document: &Document) -> Option<DomRoot<Element>> {
        let target = self.effect()?.element_target()?;
        let node = target.upcast::<Node>();
        if node.is_connected() && *node.owner_document() == *document {
            return None;
        }
        (!self.ticks_until_done()).then_some(target)
    }

    pub(crate) fn park(&self, element: &Element) {
        self.parked_on.set(Some(element));
        element.park_animation(self);
    }

    /// Take the animation from the element that holds it, if one does.
    pub(crate) fn unpark(&self) {
        if let Some(element) = self.parked_on.take() {
            element.unpark_animation(self);
        }
    }

    /// Whether `getAnimations` lists the animation: it is current or in effect.
    pub(crate) fn is_relevant(&self) -> bool {
        if self.is_removed() {
            return false;
        }
        if self.css.is_some() {
            return self
                .css_status()
                .is_some_and(|status| !status.finished || status.fills_forwards);
        }
        let Some(effect) = self.associated_effect.get() else {
            return false;
        };
        let state = self.play_state();
        if state == AnimationPlayState::Idle {
            return false;
        }
        let timing = effect.timing();
        let current_time = self.current_time();
        let current = state != AnimationPlayState::Finished &&
            current_time.is_none_or(|time| time < timing.end_time());
        current ||
            timing
                .sample(current_time, self.playback_rate.get() < 0.)
                .progress
                .is_some()
    }

    pub(crate) fn effect_changed(&self) {
        let document = self.document();
        document.script_animations().note_change(&document, self);
    }

    /// Reject a pending promise with an `AbortError` and forget it.
    fn abort_promise(&self, cx: &mut JSContext, promise: &DomRefCell<Option<TracedPromise>>) {
        let Some(promise) = promise.borrow_mut().take().map(|promise| promise.root(cx)) else {
            return;
        };
        if !promise.is_fulfilled() {
            promise.set_promise_is_handled(cx);
            promise.reject_error(cx, Error::Abort(Some("The animation was canceled".into())));
        }
    }

    fn resolve_promise(&self, cx: &mut JSContext, promise: &DomRefCell<Option<TracedPromise>>) {
        let Some(promise) = promise.borrow().as_ref().map(|promise| promise.root(cx)) else {
            return;
        };
        if !promise.is_fulfilled() {
            promise.resolve_native(cx, self);
        }
    }

    /// <https://drafts.csswg.org/web-animations-1/#update-an-animations-finished-state>
    pub(crate) fn update_finished_state(&self, cx: &mut JSContext, did_seek: bool, at_once: bool) {
        if self.css.is_some() {
            let finished = self.play_state() == AnimationPlayState::Finished;
            self.note_finished(cx, finished, at_once);
            return;
        }
        let rate = self.playback_rate.get();
        let end = self.end_time();
        let unconstrained = if did_seek {
            self.current_time()
        } else {
            match (self.timeline_time(), self.start_time.get()) {
                (Some(now), Some(start)) => Some((now - start) * rate),
                _ => None,
            }
        };

        if let Some(time) = unconstrained &&
            self.start_time.get().is_some() &&
            self.pending.get() == PendingTask::None
        {
            let previous = self.previous_current_time.get();
            if rate > 0. && time >= end {
                self.hold_time.set(Some(if did_seek {
                    time
                } else {
                    previous.map_or(end, |previous| previous.max(end))
                }));
            } else if rate < 0. && time <= 0. {
                self.hold_time.set(Some(if did_seek {
                    time
                } else {
                    previous.map_or(0., |previous| previous.min(0.))
                }));
            } else if rate != 0. {
                if did_seek &&
                    let (Some(hold), Some(now)) = (self.hold_time.get(), self.timeline_time())
                {
                    self.start_time.set(Some(now - hold / rate));
                }
                self.hold_time.set(None);
            }
        }
        self.previous_current_time.set(self.current_time());

        let finished = self.pending.get() == PendingTask::None &&
            self.play_state() == AnimationPlayState::Finished;
        self.note_finished(cx, finished, at_once);
    }

    fn note_finished(&self, cx: &mut JSContext, finished: bool, at_once: bool) {
        if !finished {
            if self.finish_notified.replace(false) {
                // The next call of `finished` makes a new promise.
                self.finished_promise.borrow_mut().take();
            }
        } else if at_once {
            self.notify_finished(cx);
        } else if !self.finish_notified.get() {
            self.global().enqueue_microtask(
                cx,
                Box::new(FinishNotificationMicrotask {
                    animation: Dom::from_ref(self),
                }),
            );
        }
    }

    /// <https://drafts.csswg.org/web-animations-1/#finish-notification-steps>
    fn notify_finished(&self, cx: &mut JSContext) {
        if !self.finish_notified.replace(true) {
            self.resolve_promise(cx, &self.finished_promise);
            self.queue_event(
                Atom::from("finish"),
                self.current_time(),
                self.end_in_document_time(),
            );
        }
    }

    /// The time on the document's timeline that is `time`, in milliseconds, on this one's.
    fn in_document_time(&self, time: f64) -> Option<f64> {
        let now = self.document().current_animation_timeline_value();
        Some(now - (self.timeline_time()? - time) / 1000.)
    }

    /// When the animation reached the end that it is at: the scheduled time of its `finish`
    /// event. Not later than now, whatever a script has set.
    fn end_in_document_time(&self) -> Option<f64> {
        let now = self.document().current_animation_timeline_value();
        let end = if self.css.is_some() {
            self.css_status()?.end
        } else {
            let rate = self.playback_rate.get();
            let boundary = if rate < 0. { 0. } else { self.end_time() };
            self.in_document_time(self.start_time.get()? + boundary / rate)?
        };
        Some(end.min(now))
    }

    /// The place of the animation in the composite order, among those of its owning element.
    fn composite_order(&self) -> CompositeOrder {
        if let Some(order) = self.order_before_finish.borrow().as_ref() {
            return order.clone();
        }
        let script = CompositeOrder::Script {
            sequence: self.sequence,
        };
        let Some(source) = self.css.as_ref() else {
            return script;
        };
        let key = AnimationSetKey::new(source.node.to_opaque(), source.pseudo_element);
        let sets = self.document().animation_manager().sets();
        let sets = sets.sets.read();
        let Some(set) = sets.get(&key) else {
            return script;
        };
        if source.is_transition {
            set.transitions
                .iter()
                .rev()
                .find(|transition| {
                    *transition.property_animation.property_id().name() == *source.name
                })
                .map_or(script, CompositeOrder::of_transition)
        } else {
            set.animations
                .iter()
                .position(|animation| animation.name == source.name)
                .map_or(script, |index| CompositeOrder::CssAnimation { index })
        }
    }

    fn finish_if_still_finished(&self, cx: &mut JSContext) {
        if !self.finish_notified.get() &&
            self.pending.get() == PendingTask::None &&
            self.play_state() == AnimationPlayState::Finished
        {
            self.notify_finished(cx);
            // Another rendering update has to send the event.
            self.effect_changed();
        }
    }

    pub(crate) fn queue_event(
        &self,
        name: Atom,
        current_time: Option<f64>,
        scheduled_time: Option<f64>,
    ) {
        self.document().script_animations().queue_event(
            self,
            name,
            current_time,
            self.timeline_time(),
            scheduled_time,
            self.composite_order(),
        );
    }

    /// Queues an event that is due now: one that a call of script or this update causes.
    pub(crate) fn queue_event_now(&self, name: Atom, current_time: Option<f64>) {
        let now = self
            .timeline_time()
            .and_then(|time| self.in_document_time(time));
        self.queue_event(name, current_time, now);
    }

    /// <https://drafts.csswg.org/web-animations-1/#ready>: run the pending play or pause task.
    pub(crate) fn run_pending_task(&self, cx: &mut JSContext) {
        let pending = self.pending.get();
        if pending == PendingTask::None {
            return;
        }
        let Some(now) = self.timeline_time() else {
            return;
        };
        self.pending.set(PendingTask::None);
        let rate = self.playback_rate.get();
        if pending == PendingTask::Play {
            if let Some(hold) = self.hold_time.get() {
                if rate == 0. {
                    self.start_time.set(Some(now));
                } else {
                    self.start_time.set(Some(now - hold / rate));
                    self.hold_time.set(None);
                }
            }
        } else if let Some(start) = self.start_time.take() &&
            self.hold_time.get().is_none()
        {
            self.hold_time.set(Some((now - start) * rate));
        }
        self.resolve_promise(cx, &self.ready_promise);
        self.update_finished_state(cx, false, true);
    }

    fn set_pending(&self, task: PendingTask) {
        if self.pending.get() == PendingTask::None {
            // The next call of `ready` makes a new promise.
            self.ready_promise.borrow_mut().take();
        }
        self.pending.set(task);
    }

    /// <https://drafts.csswg.org/web-animations-1/#playing-an-animation-section>
    pub(crate) fn play_animation(&self, cx: &mut JSContext) -> ErrorResult {
        let rate = self.playback_rate.get();
        let end = self.end_time();
        let current = self.current_time();
        if rate >= 0. && current.is_none_or(|time| time < 0. || time >= end) {
            self.hold_time.set(Some(0.));
        } else if rate < 0. && current.is_none_or(|time| time <= 0. || time > end) {
            if end.is_infinite() {
                return Err(Error::InvalidState(Some(
                    "An animation without an end cannot play backwards".into(),
                )));
            }
            self.hold_time.set(Some(end));
        } else if self.pending.get() != PendingTask::Pause && self.hold_time.get().is_none() {
            return Ok(());
        }
        if self.hold_time.get().is_some() {
            self.start_time.set(None);
        }
        self.set_pending(PendingTask::Play);
        self.update_finished_state(cx, false, false);
        self.effect_changed();
        Ok(())
    }

    /// <https://drafts.csswg.org/web-animations-1/#setting-the-current-time-of-an-animation>
    fn seek(&self, time: f64) {
        let rate = self.playback_rate.get();
        match self.timeline_time() {
            Some(now) if self.start_time.get().is_some() && self.hold_time.get().is_none() => {
                if rate == 0. {
                    self.hold_time.set(Some(time));
                } else {
                    self.start_time.set(Some(now - time / rate));
                }
            },
            _ => self.hold_time.set(Some(time)),
        }
        if self.timeline.get().is_none() || rate == 0. {
            self.start_time.set(None);
        }
        self.previous_current_time.set(None);
    }

    /// The status of the CSS animation or transition, or `None` if the style has dropped it.
    pub(crate) fn css_status(&self) -> Option<CssStatus> {
        let source = self.css.as_ref()?;
        let document = self.document();
        let now = document.current_animation_timeline_value();
        let key = AnimationSetKey::new(source.node.to_opaque(), source.pseudo_element);
        let sets = document.animation_manager().sets();
        let sets = sets.sets.read();
        let set = sets.get(&key)?;
        if source.is_transition {
            let transition = set.transitions.iter().rev().find(|transition| {
                transition.state != AnimationState::Canceled &&
                    *transition.property_animation.property_id().name() == *source.name
            })?;
            return Some(CssStatus {
                current_time: (now - transition.start_time + transition.delay) * 1000.,
                paused: false,
                finished: transition.state == AnimationState::Finished,
                fills_forwards: false,
                pending: transition.state == AnimationState::Pending,
                end: transition.start_time + transition.property_animation.duration,
            });
        }
        let animation = set.animations.iter().find(|animation| {
            animation.state != AnimationState::Canceled && animation.name == source.name
        })?;
        let (iteration, iterations) = match animation.iteration_state {
            KeyframesIterationState::Finite(current, max) => (current, max),
            KeyframesIterationState::Infinite(current) => (current, f64::INFINITY),
        };
        let progress = match animation.state {
            AnimationState::Paused(progress) => progress,
            _ => (now - animation.started_at) / animation.duration,
        };
        let finished = animation.state == AnimationState::Finished;
        let active_time = if finished {
            animation.duration * iterations
        } else {
            (iteration + progress) * animation.duration
        };
        Some(CssStatus {
            current_time: (animation.delay + active_time) * 1000.,
            paused: matches!(animation.state, AnimationState::Paused(_)),
            finished,
            fills_forwards: matches!(
                animation.fill_mode,
                AnimationFillMode::Forwards | AnimationFillMode::Both
            ),
            pending: animation.state == AnimationState::Pending,
            end: animation.started_at + animation.current_iteration_duration(),
        })
    }

    /// Change the state of the CSS animation or transition in the style system.
    fn change_css(&self, cx: &mut JSContext, change: CssChange) {
        let Some(source) = self.css.as_ref() else {
            return;
        };
        let document = self.document();
        let now = document.current_animation_timeline_value();
        let key = AnimationSetKey::new(source.node.to_opaque(), source.pseudo_element);
        let manager = document.animation_manager();
        let sets = manager.sets();
        {
            let mut sets = sets.sets.write();
            let Some(set) = sets.get_mut(&key) else {
                return;
            };
            if source.is_transition {
                for transition in set.transitions.iter_mut() {
                    if *transition.property_animation.property_id().name() != *source.name {
                        continue;
                    }
                    match change {
                        CssChange::Finish => manager.finish_transition(
                            &key,
                            transition,
                            now,
                            document.window().pipeline_id(),
                        ),
                        CssChange::Cancel => {
                            manager.forget_unsent_finish(&key, &source.name);
                            transition.state = AnimationState::Canceled;
                        },
                        // The style system cannot hold a transition.
                        CssChange::Pause | CssChange::Play => {},
                    }
                }
            } else {
                for animation in set.animations.iter_mut() {
                    if animation.name != source.name {
                        continue;
                    }
                    match (&change, &animation.state) {
                        (CssChange::Finish, _) => animation.state = AnimationState::Finished,
                        (CssChange::Cancel, _) => animation.cancel(),
                        (CssChange::Pause, AnimationState::Running | AnimationState::Pending) => {
                            animation.state = AnimationState::Paused(
                                (now - animation.started_at) / animation.duration,
                            );
                        },
                        (CssChange::Play, &AnimationState::Paused(progress)) => {
                            animation.started_at = now - progress * animation.duration;
                            animation.state = AnimationState::Running;
                        },
                        _ => {},
                    }
                }
            }
            set.dirty = true;
        }
        source.node.dirty(cx.no_gc(), NodeDamage::Style);
        document.script_animations().note_change(&document, self);
    }

    /// The style system has dropped the CSS animation or transition before its end.
    pub(crate) fn css_was_canceled(&self, cx: &mut JSContext, order: CompositeOrder, time: f64) {
        self.abort_promise(cx, &self.finished_promise);
        self.document().script_animations().queue_event(
            self,
            Atom::from("cancel"),
            None,
            self.timeline_time(),
            Some(time),
            order,
        );
    }
}

impl AnimationMethods<crate::DomTypeHolder> for Animation {
    /// <https://drafts.csswg.org/web-animations-1/#dom-animation-animation>
    fn Constructor(
        cx: &mut JSContext,
        window: &Window,
        proto: Option<HandleObject>,
        effect: Option<&AnimationEffect>,
        timeline: Option<Option<&AnimationTimeline>>,
    ) -> DomRoot<Self> {
        // Step 1. Let animation be a new Animation object.
        let animation = Animation::new_with_proto(cx, window.upcast(), proto);

        // Step 2. Run the procedure to set the timeline of an animation on animation passing timeline
        // as the new timeline; or, if the timeline argument is missing, passing the default document
        // timeline of the Document associated with the Window that is the current global object.
        match timeline {
            Some(timeline) => animation.set_the_timeline(timeline),
            None => animation.set_the_timeline(Some(window.Document().Timeline().upcast())),
        }

        // Step 3. Run the procedure to set the associated effect of an animation on animation passing
        // source as the new effect.
        animation.set_the_associated_effect(effect);

        animation
    }

    fn Id(&self) -> DOMString {
        self.id.borrow().clone()
    }

    fn SetId(&self, id: DOMString) {
        self.set_id(id);
    }

    /// <https://drafts.csswg.org/web-animations-1/#dom-animation-effect>
    fn GetEffect(&self) -> Option<DomRoot<AnimationEffect>> {
        self.associated_effect.get()
    }

    /// <https://drafts.csswg.org/web-animations-1/#dom-animation-effect>
    fn SetEffect(&self, cx: &mut JSContext, effect: Option<&AnimationEffect>) {
        // > Setting this attribute updates the object’s associated effect using
        // > the procedure to set the associated effect of an animation.
        self.set_the_associated_effect(effect);
        self.update_finished_state(cx, false, false);
        self.effect_changed();
    }

    /// <https://drafts.csswg.org/web-animations-1/#dom-animation-animation-effect-timeline-timeline>
    fn GetTimeline(&self) -> Option<DomRoot<AnimationTimeline>> {
        self.timeline.get()
    }

    /// <https://drafts.csswg.org/web-animations-1/#dom-animation-animation-effect-timeline-timeline>
    fn SetTimeline(&self, cx: &mut JSContext, timeline: Option<&AnimationTimeline>) {
        // > Setting this attribute updates the object’s timeline using the procedure
        // > to set the timeline of an animation.
        self.set_the_timeline(timeline);
        self.update_finished_state(cx, false, false);
        self.effect_changed();
    }

    fn GetStartTime(&self) -> Option<Finite<f64>> {
        if self.css.is_some() {
            let status = self.css_status()?;
            return Finite::new(self.timeline_time()? - status.current_time);
        }
        self.start_time.get().and_then(Finite::new)
    }

    /// <https://drafts.csswg.org/web-animations-1/#setting-the-start-time-of-an-animation>
    fn SetStartTime(&self, cx: &mut JSContext, time: Option<Finite<f64>>) {
        if self.css.is_some() {
            return;
        }
        let time = time.map(|time| *time);
        let previous = self.current_time();
        if self.timeline_time().is_none() && time.is_some() {
            self.hold_time.set(None);
        }
        self.start_time.set(time);
        match time {
            Some(_) if self.playback_rate.get() != 0. => self.hold_time.set(None),
            Some(_) => {},
            None => self.hold_time.set(previous),
        }
        self.pending.set(PendingTask::None);
        self.resolve_promise(cx, &self.ready_promise);
        self.previous_current_time.set(None);
        self.update_finished_state(cx, true, false);
        self.effect_changed();
    }

    fn GetCurrentTime(&self) -> Option<Finite<f64>> {
        self.current_time().and_then(Finite::new)
    }

    fn SetCurrentTime(&self, cx: &mut JSContext, time: Option<Finite<f64>>) -> ErrorResult {
        let Some(time) = time else {
            return match self.current_time() {
                Some(_) => Err(Error::Type(
                    c"currentTime may not be set to null".to_owned(),
                )),
                None => Ok(()),
            };
        };
        if self.css.is_some() {
            return Ok(());
        }
        self.seek(*time);
        if self.pending.get() == PendingTask::Pause {
            self.hold_time.set(Some(*time));
            self.start_time.set(None);
            self.pending.set(PendingTask::None);
            self.resolve_promise(cx, &self.ready_promise);
        }
        self.update_finished_state(cx, true, false);
        self.effect_changed();
        Ok(())
    }

    fn PlaybackRate(&self) -> Finite<f64> {
        Finite::wrap(self.playback_rate.get())
    }

    /// <https://drafts.csswg.org/web-animations-1/#set-the-playback-rate>
    fn SetPlaybackRate(&self, cx: &mut JSContext, rate: Finite<f64>) {
        if self.css.is_some() {
            return;
        }
        let previous = self.current_time();
        self.playback_rate.set(*rate);
        if let Some(time) = previous {
            self.seek(time);
        }
        self.update_finished_state(cx, false, false);
        self.effect_changed();
    }

    fn PlayState(&self) -> AnimationPlayState {
        self.play_state()
    }

    fn ReplaceState(&self) -> AnimationReplaceState {
        self.replace_state.get()
    }

    fn Pending(&self) -> bool {
        match self.css_status() {
            Some(status) => status.pending,
            None => self.pending.get() != PendingTask::None,
        }
    }

    /// <https://drafts.csswg.org/web-animations-1/#dom-animation-ready>
    fn Ready(&self, cx: &mut JSContext) -> RootedPromise {
        if let Some(promise) = self.ready_promise.borrow().as_ref() {
            return promise.root(cx);
        }
        let promise = Promise::new(cx, &self.global());
        *self.ready_promise.borrow_mut() = Some(promise.to_traced());
        if self.pending.get() == PendingTask::None {
            promise.resolve_native(cx, self);
        }
        promise
    }

    /// <https://drafts.csswg.org/web-animations-1/#dom-animation-finished>
    fn Finished(&self, cx: &mut JSContext) -> RootedPromise {
        if let Some(promise) = self.finished_promise.borrow().as_ref() {
            return promise.root(cx);
        }
        let promise = Promise::new(cx, &self.global());
        *self.finished_promise.borrow_mut() = Some(promise.to_traced());
        if self.pending.get() == PendingTask::None &&
            self.play_state() == AnimationPlayState::Finished
        {
            promise.resolve_native(cx, self);
        } else if self.css.is_some() {
            // A CSS animation that is only looked at from here on has to be watched.
            self.effect_changed();
        }
        promise
    }

    event_handler!(finish, GetOnfinish, SetOnfinish);
    event_handler!(cancel, GetOncancel, SetOncancel);
    event_handler!(remove, GetOnremove, SetOnremove);

    /// <https://drafts.csswg.org/web-animations-1/#canceling-an-animation-section>
    fn Cancel(&self, cx: &mut JSContext) {
        if self.play_state() == AnimationPlayState::Idle {
            return;
        }
        if self.css.is_some() {
            self.change_css(cx, CssChange::Cancel);
            // The events of a cancel are queued at once, not with the next rendering update.
            // Without a reflow: the style that still asks for it would start it again before
            // the script that cancels it can change that style.
            if let Some(source) = self.css.as_ref() {
                let document = self.document();
                let key = AnimationSetKey::new(source.node.to_opaque(), source.pseudo_element);
                document
                    .animation_manager()
                    .queue_canceled_events(document.window(), &key);
                document.script_animations().tell_canceled(cx);
            }
            return;
        }
        if self.pending.replace(PendingTask::None) != PendingTask::None {
            self.abort_promise(cx, &self.ready_promise);
        }
        self.abort_promise(cx, &self.finished_promise);
        self.queue_event_now(Atom::from("cancel"), None);
        self.finish_notified.set(false);
        self.hold_time.set(None);
        self.start_time.set(None);
        self.effect_changed();
    }

    /// <https://drafts.csswg.org/web-animations-1/#finishing-an-animation-section>
    fn Finish(&self, cx: &mut JSContext) -> ErrorResult {
        if self.css.is_some() {
            // The change moves the start time of a transition, and with it the generation.
            let order = self.composite_order();
            *self.order_before_finish.borrow_mut() = Some(order);
            self.change_css(cx, CssChange::Finish);
            self.update_finished_state(cx, true, true);
            self.order_before_finish.borrow_mut().take();
            return Ok(());
        }
        let rate = self.playback_rate.get();
        let end = self.end_time();
        if rate == 0. || (rate > 0. && end.is_infinite()) {
            return Err(Error::InvalidState(Some(
                "The animation has no end to jump to".into(),
            )));
        }
        let limit = if rate > 0. { end } else { 0. };
        self.seek(limit);
        if let Some(now) = self.timeline_time() {
            self.start_time.set(Some(now - limit / rate));
            self.hold_time.set(None);
            self.pending.set(PendingTask::None);
            self.resolve_promise(cx, &self.ready_promise);
        }
        self.update_finished_state(cx, true, true);
        self.effect_changed();
        Ok(())
    }

    fn Play(&self, cx: &mut JSContext) -> ErrorResult {
        if self.css.is_some() {
            self.change_css(cx, CssChange::Play);
            return Ok(());
        }
        self.play_animation(cx)
    }

    /// <https://drafts.csswg.org/web-animations-1/#pausing-an-animation-section>
    fn Pause(&self, cx: &mut JSContext) -> ErrorResult {
        if self.css.is_some() {
            self.change_css(cx, CssChange::Pause);
            return Ok(());
        }
        if self.play_state() == AnimationPlayState::Paused {
            return Ok(());
        }
        if self.current_time().is_none() {
            let end = self.end_time();
            if self.playback_rate.get() >= 0. {
                self.hold_time.set(Some(0.));
            } else if end.is_infinite() {
                return Err(Error::InvalidState(Some(
                    "An animation without an end cannot be held at its end".into(),
                )));
            } else {
                self.hold_time.set(Some(end));
            }
        }
        self.set_pending(PendingTask::Pause);
        self.update_finished_state(cx, false, false);
        self.effect_changed();
        Ok(())
    }

    fn UpdatePlaybackRate(&self, cx: &mut JSContext, rate: Finite<f64>) {
        self.SetPlaybackRate(cx, rate);
    }

    /// <https://drafts.csswg.org/web-animations-1/#reversing-an-animation-section>
    fn Reverse(&self, cx: &mut JSContext) -> ErrorResult {
        if self.css.is_some() || self.timeline_time().is_none() {
            return Err(Error::InvalidState(Some(
                "This animation cannot be reversed".into(),
            )));
        }
        let rate = self.playback_rate.get();
        let current = self.current_time();
        self.playback_rate.set(-rate);
        if let Some(time) = current {
            self.seek(time);
        }
        let result = self.play_animation(cx);
        if result.is_err() {
            self.playback_rate.set(rate);
        }
        result
    }

    /// <https://drafts.csswg.org/web-animations-1/#dom-animation-persist>
    fn Persist(&self) {
        if self.css.is_some() {
            return;
        }
        if self.replace_state.replace(AnimationReplaceState::Persisted) ==
            AnimationReplaceState::Removed
        {
            self.effect_changed();
        }
    }

    /// <https://drafts.csswg.org/web-animations-1/#dom-animation-commitstyles>
    fn CommitStyles(&self, cx: &mut JSContext) -> ErrorResult {
        let document = self.document();
        document
            .script_animations()
            .commit_styles(cx, &document, self)
    }
}
