// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What `script`'s runtime of the script thread needs of the engine, on Boa (issue 4 of
//! `docs/design/boa-swap/milestone-4.md`; decision D4 gives each issue a module of its own).
//!
//! Two kinds of item are here.
//!
//! - **Names that `mozjs` has**, in the modules that `mozjs` has them in, which `jsapi.rs`, `rust.rs` and
//!   `gc.rs` re-export with a glob, so that a file of `script` that names them compiles against either engine:
//!   [`jsapi::GetNonCCWObjectGlobal`], [`jsapi::JSGCParamKey`],
//!   [`jsapi::PromiseUserInputEventHandlingState`], [`rust::ParentRuntime`] and [`rust::ThreadSafeJSContext`].
//!   These are the names that section 6.1 of the milestone's document gives to this issue, because files of
//!   issues 5, 8 and 12 use them as well.
//! - **Boa's own names**, for the files of `script` that have a Boa version (`components/script/boa/runtime/`):
//!   the microtask queue ([`microtasks`]), the settings of the script thread ([`limits`]), the heap ([`heap`]) and the question that
//!   `script_bindings::script_runtime::during_gc_collection` asks ([`gc::collection_in_progress`]).
//!
//! # The microtask queue
//!
//! SpiderMonkey's job queue is the embedder's: `script` gives it a table of functions (`JobQueueTraps`) and the
//! engine calls them to enqueue a microtask and to run the queue. Boa's is a [`JobExecutor`] that the context is
//! built with, and every [`Runtime`](super::super::rust::Runtime) is built with the one of [`jobs`](super::super::jobs):
//! a queue of the jobs that the engine enqueues, run in order by whoever calls `run_jobs`. A promise job is
//! enqueued by the engine, and this module enqueues the other microtasks of the page (`queueMicrotask`, the
//! mutation observers' and the custom element reactions' steps) as Boa's generic jobs, **into the same queue**, so
//! that the two kinds run in the order in which they were enqueued, as in a browser.
//!
//! The microtask checkpoint's own steps (HTML's "perform a microtask checkpoint") are `script`'s
//! (`components/script/boa/runtime/job_queue.rs`); this module gives it what it is made of:
//! [`microtasks::enqueue`], [`microtasks::run_jobs`], [`microtasks::clear`], [`microtasks::clear_kept_objects`] and
//! the guard that says that a checkpoint is being performed ([`microtasks::begin_checkpoint`]).

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

/// Names of `js::rust::wrappers2`: `JS_GetPromiseResult`, which `script`'s runtime calls when it reports rejected
/// promises. It is not a name of issue 9 or of section 6.1 of the milestone's document, so it is this issue's.
pub mod wrappers2 {
    use std::ptr::NonNull;

    use boa_engine::JsValue;
    use boa_engine::builtins::promise::PromiseState;
    use boa_engine::object::builtins::JsPromise;

    use super::super::super::context::JSContext;
    use super::super::super::gc::{HandleObject, MutableHandleValue};
    use super::super::super::jsval::UndefinedValue;
    use super::super::super::object::object_from_raw;
    use super::super::super::value::to_jsval;

    /// Puts a promise's result in `dest` (`js::rust::wrappers2::JS_GetPromiseResult`): the value that fulfilled it,
    /// or the reason that rejected it. A promise that is still pending has no result: `dest` is `undefined`.
    ///
    /// # Safety
    /// `promise` must hold a live object, and the thread's runtime must not be in use through another
    /// `&mut JSContext` for the length of the call (it is the thread's own context that converts the value).
    ///
    /// # Panics
    /// If the object is not a promise (SpiderMonkey asserts that it is one), or the thread has no runtime.
    pub unsafe fn JS_GetPromiseResult(promise: HandleObject, mut dest: MutableHandleValue) {
        let pointer = NonNull::new(promise.get()).expect("the promise is not null");
        // SAFETY: the caller promises that the object is alive.
        let object = unsafe { object_from_raw(pointer) };
        let result = match JsPromise::from_object(object)
            .expect("JS_GetPromiseResult is given a promise")
            .state()
        {
            PromiseState::Pending => JsValue::undefined(),
            PromiseState::Fulfilled(value) | PromiseState::Rejected(value) => value,
        };
        // SAFETY: the caller promises that no other `&mut JSContext` of the thread is in use.
        let mut cx = unsafe { JSContext::get_from_thread() }.expect("the thread has a runtime");
        dest.set(to_jsval(&mut cx, &result).unwrap_or_else(UndefinedValue));
    }
}
/// Names of `js::glue`. None of this issue's are there; the module is part of decision D4's layout.
pub mod glue {}
/// Names of `js::jsval`. None of this issue's are there; the module is part of decision D4's layout.
pub mod jsval {}

/// Names of `js::jsapi`.
pub mod jsapi {
    use std::ptr::NonNull;

    use super::super::super::context::with_thread_context;
    use super::super::super::jsapi::JSObject;
    use super::super::super::object::{object_from_raw, object_to_raw, realm_of};

    /// The global object of the realm that `obj` was made in (`js::jsapi::GetNonCCWObjectGlobal`), or null if the
    /// thread has no runtime. The realm is found as `AutoRealm::new` finds it (`stand-in-slice-1.md`, row 7): the
    /// realm of a wrapper, of an object that `JS_NewObject` made, of a function, or of a global or an
    /// `Object.prototype` in the object's chain of prototypes; the current realm for any other
    /// object.
    ///
    /// # Safety
    /// `obj` must point to a live object. As on SpiderMonkey, no `&mut JSContext` may be in use that the caller
    /// has not borrowed for this call (it is the thread's own context that is asked).
    pub unsafe fn GetNonCCWObjectGlobal(obj: *mut JSObject) -> *mut JSObject {
        let Some(obj) = NonNull::new(obj) else {
            return std::ptr::null_mut();
        };
        // SAFETY: the caller promises that the object is alive, and that the context is not in use.
        let found = unsafe {
            with_thread_context(|ctx| {
                let object = object_from_raw(obj);
                let realm = realm_of(ctx, &object);
                // `Realm::global_object` is private to Boa: enter the realm, read the global, leave it
                // (as `AutoRealm::new` does).
                let left = ctx.enter_realm(realm);
                let global = ctx.global_object();
                ctx.enter_realm(left);
                object_to_raw(&global)
            })
        };
        found.unwrap_or(std::ptr::null_mut())
    }

    /// The parameters of the collector (`JSGCParamKey`): the ones that Servo's own files read or write. Boa has a
    /// counterpart for none of them but [`JSGC_BYTES`](JSGCParamKey::JSGC_BYTES) (see
    /// [`heap::parameter`](super::heap::parameter)), so the others are the names that `script`'s files of SpiderMonkey
    /// give and nothing here reads.
    #[repr(u32)]
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum JSGCParamKey {
        /// The bytes that the collector holds.
        JSGC_BYTES = 0,
        /// The most bytes that the heap may reach.
        JSGC_MAX_BYTES = 1,
        /// Whether collections are incremental.
        JSGC_INCREMENTAL_GC_ENABLED = 2,
        /// Whether a collection may be of one zone.
        JSGC_PER_ZONE_GC_ENABLED = 3,
        /// The time budget of a slice of an incremental collection.
        JSGC_SLICE_TIME_BUDGET_MS = 4,
        /// Whether the collector moves objects.
        JSGC_COMPACTING_ENABLED = 5,
        /// The time within which collections count as frequent.
        JSGC_HIGH_FREQUENCY_TIME_LIMIT = 6,
        /// The growth of the heap between collections when they are rare.
        JSGC_LOW_FREQUENCY_HEAP_GROWTH = 7,
        /// The growth of a large heap between collections when they are frequent.
        JSGC_HIGH_FREQUENCY_LARGE_HEAP_GROWTH = 8,
        /// The growth of a small heap between collections when they are frequent.
        JSGC_HIGH_FREQUENCY_SMALL_HEAP_GROWTH = 9,
        /// The size under which a heap is small.
        JSGC_SMALL_HEAP_SIZE_MAX = 10,
        /// The size over which a heap is large.
        JSGC_LARGE_HEAP_SIZE_MIN = 11,
        /// The empty chunks that the collector keeps.
        JSGC_MIN_EMPTY_CHUNK_COUNT = 12,
        /// The base of the threshold for collections that memory outside the heap asks for.
        JSGC_MALLOC_THRESHOLD_BASE = 13,
        /// The size of the heap that makes the next collection urgent.
        JSGC_URGENT_THRESHOLD_MB = 14,
    }

    /// Whether a promise was made while the user was interacting with the page
    /// (`JS::PromiseUserInputEventHandlingState`). The state is a property of the promise, which `promise.rs` sets
    /// and reads; this is its type.
    #[repr(u32)]
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum PromiseUserInputEventHandlingState {
        /// Not known, or not of interest.
        DontCare = 0,
        /// The user was interacting when the promise was made.
        HadUserInteractionAtCreation = 1,
        /// The user was not.
        DidntHaveUserInteractionAtCreation = 2,
    }
}

/// Names of `js::rust`.
pub mod rust {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::super::super::rust::JSEngineHandle;
    // Not names of `mozjs`: the Boa runtime's own modules. `js::script` is private, and `js::rust` is the module
    // of `js` that this one is re-exported into, so they are reached as `js::rust::{heap, limits, microtasks}`.
    pub use super::{heap, limits, microtasks};

    /// What a runtime that a thread starts under another thread's runtime (a worker's) needs of the parent
    /// (`js::rust::ParentRuntime`). On SpiderMonkey it is the parent's runtime, which the child shares a heap
    /// arena with. Boa's heap is the thread's own (`boa_gc` has one for each thread), so the child shares nothing
    /// with its parent but the engine: the handle is the engine's, which keeps it alive until the child's runtime
    /// is dropped.
    pub struct ParentRuntime {
        engine: JSEngineHandle,
    }

    impl ParentRuntime {
        /// A parent runtime for a child that starts on another thread.
        #[must_use]
        pub fn new(engine: JSEngineHandle) -> ParentRuntime {
            ParentRuntime { engine }
        }

        /// The engine's handle that the child's runtime is made with.
        #[must_use]
        pub fn into_engine_handle(self) -> JSEngineHandle {
            self.engine
        }
    }

    /// The part of a runtime that other threads may hold (`js::rust::ThreadSafeJSContext`): the hang monitor, the
    /// worker that is being closed and the service worker manager ask it to interrupt the script that runs on the
    /// runtime's thread. `request_interrupt_callback` is the one thing it can do.
    ///
    /// **On Boa the request ends the script** (issue 855): the engine reads the flag on loops, calls and in long
    /// built-ins, and no `catch` or `finally` runs. It asks nobody whether to go on, as SpiderMonkey asks the
    /// interrupt callback: every request of the browser means stop. The flag stays set until it is taken, so
    /// script that is run later on the thread ends at once too.
    #[derive(Clone, Debug)]
    pub struct ThreadSafeJSContext {
        interrupt: Arc<AtomicBool>,
    }

    impl ThreadSafeJSContext {
        pub(super) fn new(interrupt: Arc<AtomicBool>) -> ThreadSafeJSContext {
            ThreadSafeJSContext { interrupt }
        }

        /// The runtime of the calling thread's: the one that other threads hold when they were given the
        /// result of `Runtime::thread_safe_js_context` on it.
        #[must_use]
        pub fn current() -> ThreadSafeJSContext {
            super::this_threads_interrupt_context()
        }

        /// Asks for the script that runs on the thread to be interrupted. May be called from any thread.
        pub fn request_interrupt_callback(&self) {
            self.interrupt.store(true, Ordering::Release);
            // Running Wasm does not read the flag until the engine's epoch moves.
            #[cfg(target_pointer_width = "64")]
            crate::boa::wasm::interrupt();
        }

        /// Whether an interrupt was asked for and has not been taken.
        #[must_use]
        pub fn interrupt_requested(&self) -> bool {
            self.interrupt.load(Ordering::Acquire)
        }

        /// Takes the request: whether there was one. For the thread that runs the script.
        pub fn take_interrupt_request(&self) -> bool {
            self.interrupt.swap(false, Ordering::AcqRel)
        }
    }
}

/// Names of `js::gc`: the question that `script_bindings`' `during_gc_collection` asks of the engine.
pub mod gc {
    /// Whether the collector of this thread is freeing values now. This is what `script_bindings`'
    /// `during_gc_collection` asks (SpiderMonkey's reads `RuntimeHeapState`): a `Drop` that must not call into the
    /// collector asks it. It is `!boa_gc::finalizer_safe()`.
    #[must_use]
    pub fn collection_in_progress() -> bool {
        !boa_gc::finalizer_safe()
    }
}

/// What Boa's collector says of the thread's heap, for the memory reporter and for `JS_GetGCParameter`'s one
/// parameter that has a counterpart.
pub mod heap {
    use super::super::super::context::JSContext;
    use super::jsapi::JSGCParamKey;

    /// A parameter of the collector, as `JS_GetGCParameter` gives it. Only `JSGC_BYTES` has a counterpart on Boa:
    /// the bytes that the collector counts as allocated on this thread (the allocations of `Gc`, headers included).
    /// `None` for the others.
    #[must_use]
    pub fn parameter(_cx: &JSContext, key: JSGCParamKey) -> Option<usize> {
        match key {
            JSGCParamKey::JSGC_BYTES => Some(boa_gc::control::bytes_allocated()),
            _ => None,
        }
    }

    /// The bytes that the collector counts as allocated on this thread: what the memory reporter says of Boa's heap.
    #[must_use]
    pub fn bytes_allocated() -> usize {
        boa_gc::control::bytes_allocated()
    }

    /// The number of collections that this thread's collector has run, those of `force_collect` included.
    #[must_use]
    pub fn collections() -> usize {
        boa_gc::control::collections()
    }
}

/// The settings of a script thread's runtime that Boa has a counterpart for.
pub mod limits {
    use super::super::super::context::JSContext;

    /// The value stack of one script: Boa's `stack_size_limit`, in values. Calls from script to script run in one
    /// loop of the machine and keep their frames in a vector of values, not on the native stack, so SpiderMonkey's
    /// quota of native stack (1 MiB in `mozjs` 0.29.2) has no counterpart here. This many values take 6 MiB if a
    /// value has 16 bytes.
    pub const STACK_SIZE_LIMIT: usize = 6 * 1024 * 1024 / 16;

    /// How deep calls may nest before Boa throws a `RangeError` ("Maximum call stack size exceeded", which script
    /// can catch, as it can SpiderMonkey's). A getter, `apply` or a callback of a built-in counts twice. Boa's own
    /// default, 512, stops scripts of real pages that end (issue #1872). SpiderMonkey has no count, it stops at its
    /// quota of native stack: a plain function gets about 7,700 deep in a release build, `apply` about 6,100. This
    /// is enough for those, also where a level counts twice.
    ///
    /// The count does not protect a thread's stack. Calls from script to script do not use it. For calls through
    /// native code Boa takes more stack from the heap when it runs low (`stack-depth` in the fork), up to a budget,
    /// and then throws a `RangeError` too, but it looks only at what it needs itself: the browser's own work that
    /// a script asks for deep in such a recursion, as layout, needs far more. What keeps room for it is the size
    /// of the threads that run scripts (`SCRIPT_STACK_SIZE` of `script`), which has to grow with this number.
    pub const RECURSION_LIMIT: usize = 16_000;

    /// How many native functions of the DOM may run inside each other before the next one throws the same
    /// `RangeError`: an event listener that dispatches its event again, or a custom element whose callback makes
    /// the next one. [`RECURSION_LIMIT`] is meant for plain calls. A level through the DOM costs far more, and
    /// what it costs can grow with the depth (a walk up the ancestors, a style computed again), so an endless
    /// recursion that SpiderMonkey ends in a second kept the browser from answering for over a minute (issue
    /// #1955).
    ///
    /// SpiderMonkey has no count here either. Its quota of native stack ends such a recursion after 218 levels
    /// (an event), 227 (`attributeChangedCallback`) and 250 (`connectedCallback`) in a release build. This is
    /// just below, and low enough for a debug build: at 400 `custom-elements/many-slots-crash.html` gave no
    /// answer in its 22 s, at 200 it took 7.7 s.
    pub const NATIVE_DEPTH_LIMIT: u32 = 200;

    /// Applies the limits to the runtime of `cx`. Called by `Runtime::new` of `script`.
    pub fn apply(cx: &mut JSContext) {
        let limits = cx.state().ctx.runtime_limits_mut();
        limits.set_stack_size_limit(STACK_SIZE_LIMIT);
        limits.set_recursion_limit(RECURSION_LIMIT);
    }
}

thread_local! {
    /// Whether another thread has asked for this thread's script to be interrupted.
    static INTERRUPT: Arc<AtomicBool> = Arc::new(AtomicBool::new(false));
}

/// This thread's flag, which `Runtime::new` gives to the engine.
pub(crate) fn interrupt_flag() -> Arc<AtomicBool> {
    INTERRUPT.with(Arc::clone)
}

fn this_threads_interrupt_context() -> rust::ThreadSafeJSContext {
    rust::ThreadSafeJSContext::new(INTERRUPT.with(Arc::clone))
}

/// The microtask queue of the runtime's thread, on top of `js::jobs`.
pub mod microtasks {
    use std::cell::{Cell, RefCell};
    use std::collections::HashMap;

    use boa_engine::JsValue;
    use boa_engine::job::{GenericJob, Job};

    use super::super::super::context::{JSContext, in_native_function};
    use super::super::super::jobs;

    /// A microtask that is not a promise job: what `queueMicrotask`, the mutation observers and the custom element
    /// reactions enqueue.
    pub type Task = Box<dyn FnOnce(&mut JSContext)>;

    thread_local! {
        /// The tasks that are queued, by the number that their job holds. A task that has run, or that
        /// [`clear`] dropped, is not in it: the job that is left in the queue finds nothing and does nothing.
        static TASKS: RefCell<HashMap<u64, Task>> = RefCell::new(HashMap::new());
        static NEXT_TASK: Cell<u64> = const { Cell::new(0) };
        /// Whether a microtask checkpoint is being performed.
        static PERFORMING: Cell<bool> = const { Cell::new(false) };
    }

    /// Adds `task` to the queue, behind everything that is in it (SpiderMonkey's `EnqueueMicroTask` of a value that
    /// is not a job). It runs at the next microtask checkpoint, after the jobs that were enqueued before it, and
    /// before the ones enqueued after.
    ///
    /// It takes `&JSContext`, as `EnqueueMicroTask` does: enqueueing allocates nothing in the collector's heap, so it
    /// cannot collect.
    pub fn enqueue(cx: &JSContext, task: Task) {
        let id = NEXT_TASK.get();
        NEXT_TASK.set(id + 1);
        TASKS.with(|tasks| tasks.borrow_mut().insert(id, task));
        // SAFETY: `cx` is borrowed shared, so no `&mut JSContext` for the context is in use, and a second
        // `JSContext` of the thread is refused while a native function runs (`context.rs`). So nothing else
        // reaches the context while this reference is used, which is a push to the executor's queue.
        let ctx = unsafe { &mut (*cx.raw_cx_no_gc()).ctx };
        let realm = ctx.realm().clone();
        ctx.enqueue_job(Job::GenericJob(GenericJob::new(
            move |context| {
                // The borrow ends before the task runs: a task enqueues more tasks.
                let task = TASKS.with(|tasks| tasks.borrow_mut().remove(&id));
                if let Some(task) = task {
                    // An exception that the task leaves pending is not thrown into the jobs that follow it:
                    // a task reports its own errors (`ExceptionHandling::Report`), as on SpiderMonkey.
                    let _ = in_native_function(context, |cx| {
                        task(cx);
                        cx.clear_pending();
                    });
                }
                Ok(JsValue::undefined())
            },
            realm,
        )));
    }

    /// Drops the tasks that are queued without running them (SpiderMonkey's `job_queue_clear`, when the runtime
    /// ends). The jobs that are left in the queue do nothing. Returns how many tasks were dropped.
    ///
    /// The tasks are in a table of the thread, so the owner of the runtime calls this before it drops the
    /// runtime, as `script`'s `Runtime` does: a task that is still there when the thread ends is dropped by the
    /// thread's destructors, among Boa's.
    pub fn clear() -> usize {
        // The tasks are dropped after the table is released: a task's `Drop` may touch the table.
        let dropped = TASKS.with(|tasks| std::mem::take(&mut *tasks.borrow_mut()));
        dropped.len()
    }

    /// The number of jobs that are queued, promise jobs and tasks together.
    pub fn pending(cx: &mut JSContext) -> usize {
        jobs::pending_jobs(cx)
    }

    /// Runs the queue until it is empty, in order, the jobs that jobs enqueue included. If a job throws, `on_error`
    /// is called with the context, with the exception pending (it reports it), the exception is cleared, and the
    /// jobs that follow it run.
    pub fn run_jobs(cx: &mut JSContext, mut on_error: impl FnMut(&mut JSContext)) {
        while !jobs::run_jobs(cx) {
            on_error(cx);
            cx.clear_pending();
        }
    }

    /// ClearKeptObjects (ECMAScript's, which HTML's microtask checkpoint performs at its end): the objects that
    /// `new WeakRef(target)` and `weakRef.deref()` added to the list that keeps them alive until the end of the
    /// job are let go, so that a collection may free them.
    pub fn clear_kept_objects(cx: &mut JSContext) {
        cx.state().ctx.clear_kept_objects();
    }

    /// Says that a microtask checkpoint is being performed, until the guard is dropped, or `None` if one is
    /// (HTML's "perform a microtask checkpoint", steps 1 and 2). The guard puts it back when it is dropped, also
    /// when the checkpoint panics.
    #[must_use]
    pub fn begin_checkpoint() -> Option<CheckpointGuard> {
        if PERFORMING.replace(true) {
            return None;
        }
        Some(CheckpointGuard(()))
    }

    /// Whether a microtask checkpoint is being performed on this thread.
    #[must_use]
    pub fn performing_checkpoint() -> bool {
        PERFORMING.get()
    }

    /// The end of a checkpoint (step 7), when it is dropped.
    #[derive(Debug)]
    pub struct CheckpointGuard(());

    impl Drop for CheckpointGuard {
        fn drop(&mut self) {
            PERFORMING.set(false);
        }
    }
}

#[cfg(all(test, target_pointer_width = "64"))]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::ffi::CString;
    use std::ptr;
    use std::rc::Rc;
    use std::sync::{Mutex, OnceLock, mpsc};

    use boa_gc::{Finalize, Gc, Trace};

    use super::super::super::context::{JSContext, RawJSContext};
    use super::super::super::dom::testing;
    use super::super::super::jobs;
    use super::super::super::jsapi::{JSObject, OnNewGlobalHookOption};
    use super::super::super::jsval::{JSVal, UndefinedValue};
    use super::super::super::realm::{AutoRealm, CurrentRealm};
    use super::super::super::rust::wrappers2::{JS_NewGlobalObject, JS_NewObject};
    use super::super::super::rust::{
        CompileOptionsWrapper, HandleObject, JSEngine, JSEngineHandle, RealmOptions, Runtime,
        SIMPLE_GLOBAL_CLASS, evaluate_script,
    };
    use super::wrappers2::JS_GetPromiseResult;
    use super::{gc, heap, jsapi, limits, microtasks, rust};
    use crate::rooted;

    /// The pointer that `rooted!(in(..))` takes. Clippy's `macro_metavars_in_unsafe` lint complains of the
    /// `rooted!(&in(cx) ..)` form, so the tests use this one.
    fn raw(cx: &JSContext) -> *mut RawJSContext {
        // SAFETY: the roots that the tests make use the raw context for their own table and nothing else, and the
        // result is not kept.
        unsafe { cx.raw_cx_no_gc() }
    }

    /// A handle to the engine, which starts once in a process: a thread of its own owns it for as long as the
    /// process lives, and every test thread takes a handle for its runtime.
    fn engine_handle() -> JSEngineHandle {
        static HANDLE: OnceLock<Mutex<JSEngineHandle>> = OnceLock::new();
        HANDLE
            .get_or_init(|| {
                let (sender, receiver) = mpsc::channel();
                std::thread::spawn(move || {
                    let engine = JSEngine::init().expect("the engine starts once in a process");
                    sender.send(engine.handle()).expect("the test is waiting");
                    loop {
                        std::thread::park();
                    }
                });
                Mutex::new(receiver.recv().expect("the engine thread sends a handle"))
            })
            .lock()
            .expect("the handle is not poisoned")
            .clone()
    }

    /// Runs `test` in a runtime on a thread of its own (so under `gc-stress`, if the feature is on, and with the
    /// check at the end of the thread that no DOM object is alive), with the runtime's limits applied, as
    /// `script`'s `Runtime::new` does. The queued tasks are dropped before the runtime, as its owner does.
    fn with_runtime(test: impl FnOnce(&mut JSContext) + Send + 'static) {
        testing::on_a_thread_of_its_own(move || {
            let mut runtime = Runtime::new(engine_handle());
            limits::apply(runtime.cx());
            test(runtime.cx());
            microtasks::clear();
            drop(runtime);
        });
    }

    fn new_global(cx: &mut JSContext) -> *mut JSObject {
        let options = RealmOptions::default();
        // SAFETY: the global is rooted by the caller at once.
        unsafe {
            JS_NewGlobalObject(
                cx,
                &SIMPLE_GLOBAL_CLASS,
                ptr::null_mut(),
                OnNewGlobalHookOption::FireOnNewGlobalHook,
                &*options,
            )
        }
    }

    /// Runs `code` in `global` and gives what it returned, or `Err(())` if it threw.
    fn run(cx: &mut JSContext, global: HandleObject, code: &str) -> Result<JSVal, ()> {
        rooted!(in(raw(cx)) let mut rval = UndefinedValue());
        let options = CompileOptionsWrapper::new(cx, CString::new("test").expect("no nul"), 1);
        if evaluate_script(cx, global, code, rval.handle_mut(), options).is_err() {
            if let Some(error) = cx.take_pending() {
                eprintln!("{code:?} threw: {error:?}");
            }
            return Err(());
        }
        Ok(rval.get())
    }

    fn check(cx: &mut JSContext, global: HandleObject, code: &str) {
        let value = run(cx, global, code).unwrap_or_else(|()| panic!("{code:?} threw"));
        assert!(value.to_boolean(), "{code:?} is not true");
    }

    /// A task that appends `what` to the script's `log`, in the realm that is current when it runs.
    fn task_that_logs(what: &'static str) -> microtasks::Task {
        Box::new(move |cx| {
            let mut realm = CurrentRealm::assert(cx);
            let (global, realm) = realm.global_and_reborrow();
            run(realm, global, &format!("log.push('{what}'); true"))
                .expect("the task's script runs");
        })
    }

    #[test]
    fn promise_jobs_and_tasks_run_at_the_checkpoint_in_the_order_they_were_enqueued() {
        with_runtime(|cx| {
            rooted!(in(raw(cx)) let global = new_global(cx));
            let mut realm = AutoRealm::new_from_handle(cx, global.handle());
            let cx = &mut *realm;
            check(
                cx,
                global.handle(),
                "globalThis.log = []; Promise.resolve().then(() => log.push('p1')); true",
            );
            microtasks::enqueue(cx, task_that_logs("t1"));
            check(
                cx,
                global.handle(),
                "Promise.resolve().then(() => log.push('p2')); true",
            );
            microtasks::enqueue(cx, task_that_logs("t2"));
            // Nothing has run: the checkpoint is what runs the queue.
            check(cx, global.handle(), "log.length === 0");
            assert_eq!(microtasks::pending(cx), 4);
            microtasks::run_jobs(cx, |_| panic!("no job throws"));
            check(cx, global.handle(), "log.join() === 'p1,t1,p2,t2'");
            assert_eq!(microtasks::pending(cx), 0);
        });
    }

    #[test]
    fn a_job_that_enqueues_jobs_has_them_run_in_the_same_checkpoint_after_what_is_queued() {
        with_runtime(|cx| {
            rooted!(in(raw(cx)) let global = new_global(cx));
            let mut realm = AutoRealm::new_from_handle(cx, global.handle());
            let cx = &mut *realm;
            check(
                cx,
                global.handle(),
                "globalThis.log = [];
                 Promise.resolve().then(() => { log.push('a'); Promise.resolve().then(() => log.push('c')); });
                 Promise.resolve().then(() => log.push('b')); true",
            );
            microtasks::enqueue(
                cx,
                Box::new(|cx| {
                    microtasks::enqueue(cx, task_that_logs("later"));
                }),
            );
            microtasks::run_jobs(cx, |_| panic!("no job throws"));
            check(cx, global.handle(), "log.join() === 'a,b,c,later'");
        });
    }

    #[test]
    fn an_empty_checkpoint_does_nothing() {
        with_runtime(|cx| {
            assert_eq!(microtasks::pending(cx), 0);
            microtasks::run_jobs(cx, |_| panic!("there is no job to throw"));
            microtasks::clear_kept_objects(cx);
            assert_eq!(microtasks::pending(cx), 0);
            assert!(!cx.is_pending(), "nothing is pending");
        });
    }

    #[test]
    fn a_task_that_was_cleared_does_not_run_and_the_queue_still_works() {
        with_runtime(|cx| {
            rooted!(in(raw(cx)) let global = new_global(cx));
            let mut realm = AutoRealm::new_from_handle(cx, global.handle());
            let cx = &mut *realm;
            check(cx, global.handle(), "globalThis.log = []; true");
            let dropped = Rc::new(Cell::new(false));
            struct Flag(Rc<Cell<bool>>);
            impl Drop for Flag {
                fn drop(&mut self) {
                    self.0.set(true);
                }
            }
            let flag = Flag(dropped.clone());
            microtasks::enqueue(
                cx,
                Box::new(move |_| {
                    let _keeps = &flag;
                    panic!("a task that was cleared ran");
                }),
            );
            assert_eq!(microtasks::clear(), 1);
            assert!(
                dropped.get(),
                "clear drops the task at once, not when the thread ends"
            );
            microtasks::enqueue(cx, task_that_logs("after"));
            microtasks::run_jobs(cx, |_| panic!("no job throws"));
            check(cx, global.handle(), "log.join() === 'after'");
        });
    }

    #[test]
    fn a_task_that_throws_does_not_stop_the_ones_after_it() {
        with_runtime(|cx| {
            rooted!(in(raw(cx)) let global = new_global(cx));
            let mut realm = AutoRealm::new_from_handle(cx, global.handle());
            let cx = &mut *realm;
            check(cx, global.handle(), "globalThis.log = []; true");
            microtasks::enqueue(
                cx,
                Box::new(|cx| crate::error::throw_type_error(cx, c"a task that throws")),
            );
            microtasks::enqueue(cx, task_that_logs("after"));
            microtasks::run_jobs(cx, |_| panic!("a task reports its own errors"));
            check(cx, global.handle(), "log.join() === 'after'");
            assert!(!cx.is_pending(), "the exception did not stay pending");
        });
    }

    #[test]
    fn a_checkpoint_is_refused_while_one_is_performed_and_the_guard_gives_it_back() {
        assert!(!microtasks::performing_checkpoint());
        let guard = microtasks::begin_checkpoint().expect("none is performed");
        assert!(microtasks::performing_checkpoint());
        assert!(microtasks::begin_checkpoint().is_none());
        drop(guard);
        assert!(!microtasks::performing_checkpoint());
        // A panic in the checkpoint puts it back too.
        let result = std::panic::catch_unwind(|| {
            let _guard = microtasks::begin_checkpoint().expect("none is performed");
            panic!("the checkpoint panics");
        });
        assert!(result.is_err());
        assert!(!microtasks::performing_checkpoint());
    }

    #[test]
    fn clear_kept_objects_lets_the_collector_free_what_a_weak_reference_kept() {
        with_runtime(|cx| {
            rooted!(in(raw(cx)) let global = new_global(cx));
            let mut realm = AutoRealm::new_from_handle(cx, global.handle());
            let cx = &mut *realm;
            check(
                cx,
                global.handle(),
                "globalThis.r = (function () { return new WeakRef({ a: 1 }); })(); true",
            );
            // The target is on the list that keeps it alive until the end of the job: a collection does not free it.
            boa_gc::force_collect();
            check(cx, global.handle(), "r.deref() !== undefined");
            boa_gc::force_collect();
            check(cx, global.handle(), "r.deref() !== undefined");
            // The end of the checkpoint lets it go.
            microtasks::clear_kept_objects(cx);
            boa_gc::force_collect();
            check(cx, global.handle(), "r.deref() === undefined");
        });
    }

    /// A value whose `Drop` says whether the collector was freeing values.
    struct Probe(Rc<Cell<Option<bool>>>);

    impl Drop for Probe {
        fn drop(&mut self) {
            self.0.set(Some(gc::collection_in_progress()));
        }
    }

    impl Finalize for Probe {
        boa_gc::empty_finalize!();
    }

    // SAFETY: a probe holds no handle of the collector.
    unsafe impl Trace for Probe {
        boa_gc::empty_trace!();
    }

    #[test]
    fn the_collector_says_when_it_is_freeing_values() {
        with_runtime(|_| {
            assert!(!gc::collection_in_progress());
            let seen = Rc::new(Cell::new(None));
            drop(Gc::new(Probe(seen.clone())));
            boa_gc::force_collect();
            assert_eq!(seen.get(), Some(true), "a Drop during a collection sees it");
            assert!(!gc::collection_in_progress());
        });
    }

    #[test]
    fn the_bytes_of_the_collector_are_the_one_parameter_that_has_a_counterpart() {
        with_runtime(|cx| {
            let before = heap::parameter(cx, jsapi::JSGCParamKey::JSGC_BYTES).expect("bytes");
            let held: Vec<_> = (0..50).map(|n| Gc::new(n as u64)).collect();
            let after = heap::parameter(cx, jsapi::JSGCParamKey::JSGC_BYTES).expect("bytes");
            assert!(
                after > before,
                "50 allocations raise the count ({before} to {after})"
            );
            assert_eq!(after, heap::bytes_allocated());
            assert_eq!(
                heap::parameter(cx, jsapi::JSGCParamKey::JSGC_MAX_BYTES),
                None
            );
            drop(held);
        });
    }

    /// Runs `code`, which must be stopped by one of the runtime's limits: Boa throws a `RangeError` that the code
    /// does not catch (script can catch it, as it can SpiderMonkey's), and the context is left with it pending.
    fn assert_stopped_by_a_limit(cx: &mut JSContext, global: HandleObject, code: &str) {
        rooted!(in(raw(cx)) let mut rval = UndefinedValue());
        let options = CompileOptionsWrapper::new(cx, CString::new("test").expect("no nul"), 1);
        assert!(
            evaluate_script(cx, global, code, rval.handle_mut(), options).is_err(),
            "{code:?} was not stopped"
        );
        let error = cx.take_pending().expect("the stopped script left an error");
        let range_error = error.as_native().is_some_and(|native| {
            native.is_range() && native.message() == "Maximum call stack size exceeded"
        });
        let error = format!("{error:?}");
        assert!(
            range_error,
            "{code:?} ended with another error: {}",
            &error[..error.len().min(200)]
        );
    }

    /// Endless recursion, in script and through native functions, ends in a `RangeError`, which script can catch,
    /// and the runtime goes on. The thread of a test has 2 MiB, and the threads that run scripts have more, so a
    /// run that passes here passes there.
    #[test]
    fn deep_recursion_stops_the_script_and_is_not_a_crash() {
        with_runtime(|cx| {
            rooted!(in(raw(cx)) let global = new_global(cx));
            let mut realm = AutoRealm::new_from_handle(cx, global.handle());
            let cx = &mut *realm;
            assert_eq!(
                cx.state().ctx.runtime_limits().recursion_limit(),
                limits::RECURSION_LIMIT
            );
            assert_eq!(
                cx.state().ctx.runtime_limits().stack_size_limit(),
                limits::STACK_SIZE_LIMIT
            );
            // Script to script.
            assert_stopped_by_a_limit(cx, global.handle(), "function f() { return f() + 1; } f()");
            // Through a native function at each step.
            assert_stopped_by_a_limit(
                cx,
                global.handle(),
                "function g() { return [1].map(g); } g()",
            );
            // Through an accessor and through a proxy.
            assert_stopped_by_a_limit(
                cx,
                global.handle(),
                "var o = { get x() { return this.x; } }; o.x",
            );
            assert_stopped_by_a_limit(
                cx,
                global.handle(),
                "var p = new Proxy({}, { get(target, key, receiver) { return receiver[key]; } }); p.x",
            );
            // Script can catch the error and go on, at the limit and afterwards.
            check(
                cx,
                global.handle(),
                "function h() { return h() + 1; } function t() { try { h(); } catch (e) { return e instanceof RangeError; } } t()",
            );
            check(
                cx,
                global.handle(),
                "function m() { return [1].map(m); } function u() { try { m(); } catch (e) { return e instanceof RangeError; } } u()",
            );
            // The runtime is usable afterwards.
            check(cx, global.handle(), "1 + 1 === 2");
        });
    }

    /// Scripts that end, but nest their calls deeply, run: issue #1872. The depths are near to what
    /// SpiderMonkey reaches in a release build.
    #[test]
    fn deep_recursion_that_ends_is_not_stopped() {
        with_runtime(|cx| {
            rooted!(in(raw(cx)) let global = new_global(cx));
            let mut realm = AutoRealm::new_from_handle(cx, global.handle());
            let cx = &mut *realm;
            for code in [
                "function f(n) { return n ? f(n - 1) : true; } f(7600)",
                "function g(n) { return n ? [n - 1].map(g)[0] : true; } g(1900)",
                "var o = { n: 5400, get x() { return --this.n ? this.x : true; } }; o.x",
                "function h(n) { return n ? h.apply(null, [n - 1]) : true; } h(6100)",
            ] {
                check(cx, global.handle(), code);
            }
        });
    }

    /// Functions are parsed when they are first called (`docs/design/boa-speed.md`, section 8). A page must not
    /// notice: an error of the syntax in a function that nobody calls still stops the script before it runs, a
    /// function keeps its text and sees the variables around it, and recursion still ends in a `RangeError`.
    #[test]
    fn functions_wait_for_their_first_call_and_a_page_does_not_notice() {
        with_runtime(|cx| {
            rooted!(in(raw(cx)) let global = new_global(cx));
            let mut realm = AutoRealm::new_from_handle(cx, global.handle());
            let cx = &mut *realm;
            assert!(cx.state().ctx.late_functions());
            assert!(
                run(
                    cx,
                    global.handle(),
                    "globalThis.ran = true; function never() { let a; let a; }"
                )
                .is_err()
            );
            for code in [
                "typeof ran === 'undefined'",
                "function f(a) { /* kept */ return a + 1; } f.toString() === 'function f(a) { /* kept */ return a + 1; }' && f(1) === 2",
                "(function () { let n = 1; function add() { n += 1; } add(); add(); return n; })() === 3",
                "function r() { return r() + 1; } let kind; try { r(); } catch (e) { kind = e instanceof RangeError; } kind",
                // `using` in the head of a `for` loop (issue #885), where the check has to tell it from a name, and
                // directly in the body of a function (issue #2916).
                "function b() { const log = [], r = n => ({ [Symbol.dispose]() { log.push('-' + n); } }); (() => { using x = r(1), y = r(2); log.push('body'); })(); return log.join(' '); } b() === 'body -2 -1'",
                "function u() { const log = [], r = n => ({ [Symbol.dispose]() { log.push('-' + n); } }); for (using x of [r(1), r(2)]) log.push('body'); for (using y = r(3); ; ) break; return log.join(' '); } u() === 'body -1 body -2 -3'",
                "function o() { var using, n = 0; for (using of [1, 2]) n += using; return n; } o() === 3",
                "function w() { const log = []; async function a() { for (await using x = { [Symbol.asyncDispose]() { log.push('-1'); } }; ; ) { log.push('body'); break; } } return a() instanceof Promise && log.join(' '); } w() === 'body -1'",
                // A variable of a direct `eval` (issue #725): a closure made before sees it, and the next call has none.
                "function e(d) { const g = () => typeof c; if (d) eval('var c = 1'); return g(); } e(1) === 'number' && e(0) === 'undefined'",
                "function m() { let c = 'let'; return d => { if (d) eval('var c = 1'); return eval('c'); }; } const q = m(); q(1) === 1 && q(0) === 'let'",
            ] {
                check(cx, global.handle(), code);
            }
        });
    }

    #[test]
    fn the_global_of_an_object_is_the_global_of_its_realm() {
        with_runtime(|cx| {
            rooted!(in(raw(cx)) let first = new_global(cx));
            rooted!(in(raw(cx)) let second = new_global(cx));
            // SAFETY: the globals are rooted, and nothing else uses the context.
            unsafe {
                assert_eq!(jsapi::GetNonCCWObjectGlobal(first.get()), first.get());
                assert_eq!(jsapi::GetNonCCWObjectGlobal(second.get()), second.get());
                assert!(jsapi::GetNonCCWObjectGlobal(ptr::null_mut()).is_null());
            }
            // An object that a realm made has that realm's global, also once another realm is current.
            rooted!(in(raw(cx)) let object = {
                let mut realm = AutoRealm::new_from_handle(cx, second.handle());
                // SAFETY: the object is rooted at once.
                unsafe { JS_NewObject(&mut realm, &SIMPLE_GLOBAL_CLASS) }
            });
            let mut realm = AutoRealm::new_from_handle(cx, first.handle());
            let _ = &mut realm;
            // SAFETY: the object and the globals are rooted.
            let found = unsafe { jsapi::GetNonCCWObjectGlobal(object.get()) };
            assert_eq!(found, second.get());
        });
    }

    #[test]
    fn a_request_from_another_thread_ends_the_script_that_runs() {
        with_runtime(|cx| {
            rooted!(in(raw(cx)) let global = new_global(cx));
            let context = rust::ThreadSafeJSContext::current();
            let sent = context.clone();
            let asking = std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(200));
                sent.request_interrupt_callback();
            });
            // Without the request this never ends; `catch` and `finally` do not see it.
            let ended = run(
                cx,
                global.handle(),
                "var seen = false; try { for (;;) {} } catch (e) { seen = true; } finally { seen = true; }",
            );
            assert!(ended.is_err());
            asking.join().expect("the thread ends");
            assert!(context.take_interrupt_request());
            // The runtime goes on.
            check(cx, global.handle(), "seen === false");
        });
    }

    #[test]
    fn a_request_from_another_thread_ends_a_checkpoint_of_native_jobs() {
        with_runtime(|cx| {
            rooted!(in(raw(cx)) let global = new_global(cx));
            let mut realm = AutoRealm::new_from_handle(cx, global.handle());
            let cx = &mut *realm;
            // Each job makes the next one, and none of them runs a line of script.
            check(
                cx,
                global.handle(),
                "var v = {}; var p = Promise.resolve(v); v.then = Promise.prototype.then.bind(p); \
                 Promise.resolve(v); true",
            );
            let context = rust::ThreadSafeJSContext::current();
            let sent = context.clone();
            let asking = std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(200));
                sent.request_interrupt_callback();
            });
            microtasks::run_jobs(cx, |_| panic!("no job throws"));
            asking.join().expect("the thread ends");
            assert!(
                context.take_interrupt_request(),
                "the checkpoint ended by itself"
            );
            assert_eq!(microtasks::pending(cx), 0);
        });
    }

    #[test]
    fn an_interrupt_for_an_overdue_script_keeps_the_hosts_microtasks() {
        with_runtime(|cx| {
            rooted!(in(raw(cx)) let global = new_global(cx));
            let mut realm = AutoRealm::new_from_handle(cx, global.handle());
            let cx = &mut *realm;
            check(
                cx,
                global.handle(),
                "var log = []; Promise.resolve().then(() => log.push('job')); true",
            );
            microtasks::enqueue(cx, task_that_logs("task"));
            let context = rust::ThreadSafeJSContext::current();
            context.request_interrupt_callback();
            jobs::interrupt_ends_only_what_runs_while(Some(|| true));
            microtasks::run_jobs(cx, |_| panic!("no job throws"));
            jobs::interrupt_ends_only_what_runs_while(None);
            assert!(
                !context.take_interrupt_request(),
                "the task took the request"
            );
            assert_eq!(microtasks::pending(cx), 0);
            check(cx, global.handle(), "log.join() === 'task'");
        });
    }

    #[test]
    fn the_interrupt_that_another_thread_asks_for_is_recorded() {
        with_runtime(|_| {
            let context = rust::ThreadSafeJSContext::current();
            assert!(!context.interrupt_requested());
            let sent = context.clone();
            std::thread::spawn(move || sent.request_interrupt_callback())
                .join()
                .expect("the thread ends");
            assert!(context.interrupt_requested());
            // A second handle to the same thread's runtime sees it, and the thread takes the request once.
            assert!(rust::ThreadSafeJSContext::current().take_interrupt_request());
            assert!(!context.take_interrupt_request());
        });
    }

    #[test]
    fn a_child_runtime_of_another_thread_has_a_heap_of_its_own() {
        with_runtime(|cx| {
            rooted!(in(raw(cx)) let global = new_global(cx));
            check(cx, global.handle(), "globalThis.parentOnly = 1; true");
            let parent = rust::ParentRuntime::new(engine_handle());
            // The worker's thread has its own runtime, started from the parent's handle, and does not see the
            // parent's globals.
            testing::on_a_thread_of_its_own(move || {
                let mut child = Runtime::new(parent.into_engine_handle());
                {
                    let cx = child.cx();
                    rooted!(in(raw(cx)) let global = new_global(cx));
                    let value = run(
                        cx,
                        global.handle(),
                        "typeof parentOnly === 'undefined' && 2 * 3 === 6",
                    )
                    .expect("the script runs");
                    assert!(value.to_boolean());
                }
                microtasks::clear();
                drop(child);
            });
        });
    }

    /// The tasks that a test enqueues from Rust are ones that leave a record that outlives them.
    #[test]
    fn the_order_is_kept_with_many_tasks() {
        with_runtime(|cx| {
            let seen = Rc::new(RefCell::new(Vec::new()));
            for n in 0..200 {
                let seen = seen.clone();
                microtasks::enqueue(cx, Box::new(move |_| seen.borrow_mut().push(n)));
            }
            microtasks::run_jobs(cx, |_| panic!("no job throws"));
            assert_eq!(*seen.borrow(), (0..200).collect::<Vec<_>>());
        });
    }

    /// The result that `JS_GetPromiseResult` gives for the promise that the global's property `name` holds.
    fn promise_result(cx: &mut JSContext, global: HandleObject, name: &str) -> JSVal {
        let promise = run(cx, global, name).expect("the property is readable");
        rooted!(in(raw(cx)) let promise = promise.to_object());
        rooted!(in(raw(cx)) let mut result = UndefinedValue());
        // SAFETY: the promise is rooted, and nothing else uses the context.
        unsafe { JS_GetPromiseResult(promise.handle(), result.handle_mut()) };
        result.get()
    }

    #[test]
    fn a_promise_result_is_its_value_or_reason_and_undefined_while_pending() {
        with_runtime(|cx| {
            rooted!(in(raw(cx)) let global = new_global(cx));
            let mut realm = AutoRealm::new_from_handle(cx, global.handle());
            let cx = &mut *realm;
            check(
                cx,
                global.handle(),
                "globalThis.done = Promise.resolve(42);
                 globalThis.failed = Promise.reject(7);
                 failed.catch(() => {});
                 globalThis.waiting = new Promise(() => {});
                 globalThis.text = Promise.resolve('words');
                 true",
            );
            microtasks::run_jobs(cx, |_| panic!("no job throws"));
            assert_eq!(promise_result(cx, global.handle(), "done").to_int32(), 42);
            assert_eq!(promise_result(cx, global.handle(), "failed").to_int32(), 7);
            assert!(promise_result(cx, global.handle(), "waiting").is_undefined());
            assert!(promise_result(cx, global.handle(), "text").is_string());
        });
    }
}
