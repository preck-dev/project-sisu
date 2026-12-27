// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The Boa versions of `dom/promise/promise.rs`, `dom/bindings/function.rs`, the pieces of the streams and
//! `dom/node/customelementregistry.rs`: issue 8 of `docs/design/boa-swap/milestone-4.md`.
//!
//! Most of what the issue owns is in the files themselves: they keep SpiderMonkey's text and put
//! `#[cfg(feature = "spidermonkey")]` on the two native functions of `promise.rs` and on `native_raw_obj_fn!` of
//! `function.rs`, which differ in their signature (the names that Boa's stand-in adds are in
//! `preck/js/src/boa/script/promises.rs`, and its documentation says how a native function is made). What is
//! here is what does not fit in them: the host's rejection tracker.
//!
//! # The rejection tracker
//!
//! | `script_runtime.rs` (SpiderMonkey) | Here |
//! | --- | --- |
//! | `SetPromiseRejectionTrackerCallback(promise_rejection_tracker)`: the engine calls the function **at once**, in the realm of the rejection, with `muted_errors`, the promise and `Unhandled` or `Handled` | The hook of the context (`js::jobs`) keeps the promise and calls [`notify_rejection_tracker`] **at once**, which takes it (`js::rust::rejections`, started by [`start_rejection_tracker`]). So the task of `rejectionhandled` has the same place among the other tasks on both builds |
//! | the global of the call (`GlobalScope::from_current_realm`) | the global of the realm that was current when the hook was told, which the hook keeps with the promise: the notification is made later, with no realm entered, and a promise of Boa does not say its realm |
//! | `muted_errors` (a classic script with muted errors, step 2) | The stand-in's hook drops the promise itself (`js::rust::mute_rejections_of`, called when such a script is compiled). Boa keeps no flag on a script, so it goes by the file of the script that the code of the innermost call belongs to; the code of `eval` and `new Function` belongs to the script that made it, a job runs as the script that added it, and for a timer the host names the script that set it (`js::jobs::run_for`, `event_loop/timers.rs`). A string that the host has compiled with no script named belongs to a muted one |
//!
//! The steps are the same as SpiderMonkey's. One difference in what the engine tells: a promise that script
//! handled while it was pending is never told as `Handled` (it was not rejected then), and one that was
//! rejected and handled within the same checkpoint is told as both, in order, and so is added to the list and
//! taken off it.

use js::context::JSContext;
use js::jsapi::{Heap, PromiseRejectionHandlingState};
use js::jsval::UndefinedValue;
use js::rust::rejections;

use crate::dom::bindings::inheritance::Castable;
use crate::dom::bindings::refcounted::{Trusted, TrustedPromise};
use crate::dom::bindings::reflector::DomGlobal;
use crate::dom::event::{Event, EventBubbles, EventCancelable};
use crate::dom::eventtarget::EventTarget;
use crate::dom::globalscope::GlobalScope;
use crate::dom::promise::Promise;
use crate::dom::promiserejectionevent::PromiseRejectionEvent;

/// Starts the rejection tracker for the thread's context: from now on [`notify_rejection_tracker`] is called for
/// each promise that the engine tells the host about. Called when the runtime is made.
pub(crate) fn start_rejection_tracker(cx: &mut JSContext) {
    rejections::track(cx);
    rejections::tell(cx, notify_rejection_tracker);
}

/// <https://html.spec.whatwg.org/multipage/#the-hostpromiserejectiontracker-implementation>, for each promise
/// that the engine told the host about and that was not taken yet, in order (see the module's documentation).
#[expect(unsafe_code)]
fn notify_rejection_tracker(cx: &mut JSContext) {
    for (slot, state, global) in rejections::take(cx) {
        // SAFETY: the slot is a root of the promise, and lives to the end of this iteration.
        let promise = unsafe { slot.handle() };

        // Step 1. Let script be the running script.
        // Step 2. If script is a classic script and script's muted errors is true, then return.
        // (The stand-in's hook does this: such a promise is not told.)

        // Step 3. The global of the realm that the engine told it in. No realm may be entered here, so the
        // promise, which does not say its realm on Boa, cannot be asked (issue #1449).
        let Some(global) = global else {
            continue;
        };
        // SAFETY: the slot roots the global of a DOM object.
        let global = unsafe { GlobalScope::from_object(global.handle().get()) };
        match state {
            // Step 4.
            PromiseRejectionHandlingState::Unhandled => {
                global.add_uncaught_rejection(promise);
            },
            // Step 5.
            PromiseRejectionHandlingState::Handled => {
                // Step 5-1.
                if global
                    .get_uncaught_rejections()
                    .borrow()
                    .contains(&Heap::boxed(promise.get()))
                {
                    global.remove_uncaught_rejection(promise);
                    continue;
                }

                // Step 5-2.
                if !global
                    .get_consumed_rejections()
                    .borrow()
                    .contains(&Heap::boxed(promise.get()))
                {
                    continue;
                }

                // Step 5-3.
                global.remove_consumed_rejection(promise);

                let target = Trusted::new(global.upcast::<EventTarget>());
                let promise = Promise::new_with_js_promise(cx, promise);
                let trusted_promise = TrustedPromise::from(&promise);

                // Step 5-4.
                global.task_manager().dom_manipulation_task_source().queue(
                    task!(rejection_handled_event: move |cx| {
                        let target = target.root();
                        let root_promise = trusted_promise.root(cx);

                        rooted!(&in(cx) let mut reason = UndefinedValue());
                        root_promise.result(reason.handle_mut());

                        let event = PromiseRejectionEvent::new(
                            cx,
                            &target.global(),
                            atom!("rejectionhandled"),
                            EventBubbles::DoesNotBubble,
                            EventCancelable::Cancelable,
                            &root_promise,
                            reason.handle(),
                        );

                        event.upcast::<Event>().fire(cx, &target);
                    }),
                );
            },
        }
    }
}
