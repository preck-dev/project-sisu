// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `runtime/job_queue.rs` on Boa (issue 4 of `docs/design/boa-swap/milestone-4.md`): the microtask queue and the
//! microtask checkpoint, over the job executor that every runtime of `js` is built with (`js::jobs`).
//!
//! | `job_queue.rs` (SpiderMonkey) | Here |
//! | --- | --- |
//! | `JobQueue` (a `RustJobQueue` made from `JOB_QUEUE_TRAPS`, set on the context with `SetJobQueue`) | [`JobQueue`], which has nothing to hold: the executor is in the context since `js::rust::Runtime::new` made it, and `set_on_context` does nothing |
//! | `get_host_defined_global`, `get_host_defined_data` (the incumbent global of a promise job, which the engine asks the embedder for when a promise reaction is made) | The stand-in's `HostMakeJobCallback` keeps the incumbent global, and the job runs in the entry settings object of its realm (`js::jobs::settings_with`, in `boa/runtime/script_runtime.rs`). |
//! | `run_jobs` (the engine asks the embedder to run the queue) | [`job_queue_microtask_checkpoint`] runs it: Boa does not ask |
//! | `trace_non_gc_things_micro_task` (the engine asks the embedder to trace what a task holds) | **None.** A task is a closure in a job, outside the collector's heap, and what it holds is rooted by being held (`Dom`, `Heap`, `Trusted`) |
//! | `enqueue` (`EnqueueMicroTask` of a `PrivateValue` that points at a `Box<Box<dyn MicrotaskRunnable>>`) | [`enqueue`]: a generic job of Boa's executor that runs the runnable, **in the queue that promise jobs are in**, so the two run in the order they were enqueued |
//! | `job_queue_microtask_checkpoint`, with its `draining` flag in the queue | [`job_queue_microtask_checkpoint`], with the flag in `js` (`microtasks::begin_checkpoint`): a guard, which also puts it back when the checkpoint panics |
//! | `ClearKeptObjects` (step 6) | `microtasks::clear_kept_objects`, which is `Context::clear_kept_objects` of Boa: the objects that `new WeakRef(target)` and `deref` added to the list that keeps them until the end of the job |
//! | `job_queue_clear` | [`job_queue_clear`], which drops the tasks that are queued without running them |
//!
//! What a promise job does when it runs is Boa's own (the engine runs the reaction in the realm it was made in);
//! the rejection tracking that step 4 needs (the unhandled-rejection state of `promise.rs`) is filled in as the engine
//! tells the host, as on SpiderMonkey (issue 8, `boa/promise`).
//! The tests of the queue are in `preck/js/src/boa/script/runtime.rs`, which has the logic: this file is the
//! steps of HTML's algorithm around it, which need a `script` that builds (milestone 4, issue 14).

use js::context::JSContext;
use js::realm::CurrentRealm;
use js::rust::microtasks;

use crate::boa::runtime::finalization_registry::queue_registry_cleanups;
use crate::dom::bindings::error::report_pending_exception;
use crate::dom::bindings::root::DomRoot;
use crate::dom::globalscope::GlobalScope;
use crate::runtime::job_queue::MicrotaskRunnable;
use crate::runtime::script_runtime::notify_about_rejected_promises;

/// The microtask queue of the thread. SpiderMonkey's holds the table of functions that the engine calls; Boa's
/// executor is in the context (see the table above), so this holds nothing, and is there for the field of
/// `Runtime` that keeps the queue's place in the order of its fields.
pub(crate) struct JobQueue;

impl JobQueue {
    pub(crate) fn new() -> Self {
        JobQueue
    }

    /// SpiderMonkey's `SetJobQueue`. The context of a runtime of `js` has its executor from the start.
    pub(crate) fn set_on_context(&self, _cx: &JSContext) {}
}

/// Add a new microtask to this queue. It will be invoked as part of the next
/// microtask checkpoint, after what is queued now and before what is queued later.
pub(crate) fn enqueue(cx: &JSContext, task: Box<dyn MicrotaskRunnable>) {
    microtasks::enqueue(cx, Box::new(move |cx| task.handler(cx)));
}

/// <https://html.spec.whatwg.org/multipage/#perform-a-microtask-checkpoint>
/// Perform a microtask checkpoint, executing all queued microtasks until the queue is empty.
pub(crate) fn job_queue_microtask_checkpoint(
    cx: &mut JSContext,
    globalscopes: Vec<DomRoot<GlobalScope>>,
) {
    // Step 1. If the event loop's performing a microtask checkpoint is true, then return.
    // Step 2. Set the event loop's performing a microtask checkpoint to true.
    // (The guard sets it back to false when it is dropped: step 7, also if a step panics.)
    let Some(_performing) = microtasks::begin_checkpoint() else {
        return;
    };

    debug!("Now performing a microtask checkpoint");

    // Step 3. While the event loop's microtask queue is not empty:
    // The queue holds promise jobs and the other microtasks in the order they were enqueued. A job that throws is
    // reported, as an error in script is, and the jobs after it run.
    // A checkpoint can come inside a timer's call (`timers.rs`), where the engine is told of the timer's script.
    // What the microtasks call is not the timer's, so that no script is named for them.
    js::jobs::run_for(cx, &Default::default(), |cx| {
        microtasks::run_jobs(cx, |cx| {
            let mut realm = CurrentRealm::assert(cx);
            report_pending_exception(&mut realm);
        });
    });

    // Step 4. For each environment settings object settingsObject whose responsible
    // event loop is this event loop, notify about rejected promises given
    // settingsObject's global object.
    for global in &globalscopes {
        notify_about_rejected_promises(cx, global);
    }

    // https://html.spec.whatwg.org/multipage/#perform-a-microtask-checkpoint
    // Step 5. Cleanup Indexed Database transactions.
    // https://w3c.github.io/IndexedDB/#cleanup-indexed-database-transactions
    // “These steps are invoked by [HTML]. They ensure that transactions created by a script call
    // to transaction() are deactivated once the task that invoked the script has completed.”
    for global in globalscopes.iter() {
        if let Some(factory) = global.indexeddb_factory() {
            let _ = factory.cleanup_indexeddb_transactions(cx);
        }
    }

    // Step 6. Perform ClearKeptObjects().
    microtasks::clear_kept_objects(cx);

    // Not a step of the algorithm: the `FinalizationRegistry`s that a collection left something to clean up get
    // their tasks.
    queue_registry_cleanups(cx);

    // Step 7. Set the event loop's performing a microtask checkpoint to false.
    // (When `_performing` is dropped, at the end of this function.)

    // TODO: Step 8. Record timing info for microtask checkpoint.
}

/// Drops the microtasks that are queued, without running them. Called when the runtime ends.
pub(crate) fn job_queue_clear(_cx: &JSContext) {
    microtasks::clear();
}
