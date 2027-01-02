// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `js::jobs`: the job executor and the host's rejection hook of a runtime on Boa.
//!
//! Both were written for the trial (`preck/dom-trial`, issue #148), which builds its own context with
//! them, and moved here for the tests of promises in the generated glue (issue 18 of
//! `docs/design/boa-swap/milestone-3.md`): every [`Runtime`](super::rust::Runtime) is built with
//! them, and the trial uses these.
//!
//! - [`Jobs`] is a queue of the jobs that the engine enqueues, run by whoever calls [`run_jobs`] (the
//!   page's microtask checkpoint), in order, and nothing else. It holds promise jobs, generic ones and the
//!   job of an `import()`. The job of a `FinalizationRegistry` is no microtask: it is kept beside the queue,
//!   and the host, which has the page's event loop, asks which are ready ([`take_ready_cleanups`]) and runs
//!   each in a task ([`run_cleanup`]).
//! - [`Hooks`] writes down what the engine tells the host about rejected promises: a promise that is
//!   rejected with no handler, and a handler that is added to a promise that was rejected
//!   (HostPromiseRejectionTracker). [`take_rejections`] gives what it wrote for a runtime.
//! - `HostModules` is the module loader: it gives an `import()` and `import.meta` to the host
//!   ([`set_module_hooks`](super::modules::set_module_hooks)) and loads nothing itself. **A runtime's context
//!   must be given a loader:** Boa's default one reads the files below the directory that the browser was
//!   started in, which a page could then `import()`.
//!
//! The hooks also ask the host whether script may compile a string (`eval`, `Function`), and what text an object
//! given to `eval` stands for ([`check_compiled_strings_with`]): `script` sets `JSSecurityCallbacks` for these on
//! SpiderMonkey.
//!
//! SpiderMonkey has neither as such: `script` gives it a job queue of its own (`JS::SetJobQueue`) and a
//! rejection callback (`SetPromiseRejectionTrackerCallback`), which are milestone 4's. So these are Boa's
//! names, not `mozjs`'s.

use std::cell::{Cell, RefCell};
use std::collections::{HashSet, VecDeque};
use std::path::Path;
use std::pin::pin;
use std::ptr::NonNull;
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::task::{self, Poll, Waker};

#[cfg(target_pointer_width = "64")]
use boa_engine::builtins::error::StackTrace;
use boa_engine::builtins::promise::{OperationType, Promise, PromiseState};
#[cfg(target_pointer_width = "64")]
use boa_engine::context::intrinsics::Intrinsics;
use boa_engine::context::{CompilationType as BoaCompilationType, CompileStrings, HostHooks};
use boa_engine::error::ThrownBy;
use boa_engine::job::{
    FinalizationRegistryCleanupJob, GenericJob, Job, JobCallback, JobExecutor, NativeAsyncJob,
    PromiseJob,
};
use boa_engine::module::{DynamicImport, Module, ModuleLoader, ModuleRequest, Referrer};
use boa_engine::object::JsObject;
use boa_engine::object::builtins::{JsFunction, JsPromise, JsWeakMap};
use boa_engine::realm::Realm;
use boa_engine::vm::ActiveRunnable;
use boa_engine::{
    Context, JsData, JsError, JsNativeError, JsResult, JsString, JsValue, Script, Source,
};
use boa_gc::{Finalize, Trace};

use super::context::{JSContext, in_native_function};
use super::gc::Heap;
use super::jsapi::{CompilationType, JSObject};
use super::modules::ModuleHooks;
use super::object::{object_from_raw, object_to_raw};

/// A job executor: a queue of the jobs that the engine enqueues, run by whoever calls `run_jobs` (the
/// page's microtask checkpoint), in order, and nothing else. The jobs of the `FinalizationRegistry`s are kept
/// beside it, for the host ([`take_ready_cleanups`]).
#[derive(Default)]
pub struct Jobs {
    queue: RefCell<VecDeque<Queued>>,
    enqueued: Cell<usize>,
    ran: Cell<usize>,
    cleanups: RefCell<Vec<Cleanup>>,
    next_cleanup: Cell<u64>,
}

thread_local! {
    /// What [`interrupt_ends_only_what_runs_while`] was given.
    static OVERDUE: Cell<Option<fn() -> bool>> = const { Cell::new(None) };
}

/// While `overdue` says yes, an interrupt is for the script that has had its time and not for the whole thread (the
/// last handlers of a closed tab, issue #1391): the executor then drops the promise jobs, which would be that
/// script's next step, and runs the other jobs, the host's own microtasks. Other pages of the thread wait for
/// those: a mutation observer's notification that is dropped is never queued again. Each of them runs with the
/// interrupt request taken, so whoever asks for the interrupt asks again while script still runs, and asks again
/// afterwards if the thread is to end. `None`: an interrupt drops every job.
pub fn interrupt_ends_only_what_runs_while(overdue: Option<fn() -> bool>) {
    OVERDUE.set(overdue);
}

/// A job of the queue.
enum Queued {
    Promise(PromiseJob),
    Generic(GenericJob),
    /// An `import()`.
    Import(NativeAsyncJob),
}

/// The job of a `FinalizationRegistry`: there is one for each that script has made, for as long as it lives.
struct Cleanup {
    id: u64,
    job: FinalizationRegistryCleanupJob,
    /// Whether [`take_ready_cleanups`] has given it to the host. It is given once: when it has run, the engine
    /// enqueues it again, as a new one.
    given: bool,
}

impl Jobs {
    /// The number of jobs waiting.
    #[must_use]
    pub fn pending(&self) -> usize {
        self.queue.borrow().len()
    }

    /// The number of jobs that the engine has enqueued, in all.
    #[must_use]
    pub fn enqueued(&self) -> usize {
        self.enqueued.get()
    }

    /// The number of jobs that have run, in all.
    #[must_use]
    pub fn ran(&self) -> usize {
        self.ran.get()
    }
}

impl JobExecutor for Jobs {
    /// Every kind of job has an arm, and there is no wildcard: a new kind in Boa does not compile here.
    fn enqueue_job(self: Rc<Self>, job: Job, _: &mut Context) {
        let queued = match job {
            Job::PromiseJob(job) => Queued::Promise(job),
            Job::GenericJob(job) => Queued::Generic(job),
            Job::AsyncJob(job) => Queued::Import(job),
            Job::FinalizationRegistryCleanupJob(job) => {
                let id = self.next_cleanup.get();
                self.next_cleanup.set(id + 1);
                self.cleanups.borrow_mut().push(Cleanup {
                    id,
                    job,
                    given: false,
                });
                return;
            },
            // `Atomics.waitAsync` with a time limit is the one thing in the engine that makes a job with a time,
            // and a page has no `Atomics` (`remove_shared_memory` in `dom/wrap.rs`).
            Job::TimeoutJob(_) | Job::IntervalJob(_) => {
                unreachable!("nothing that a page has makes a job with a time")
            },
        };
        self.enqueued.set(self.enqueued.get() + 1);
        self.queue.borrow_mut().push_back(queued);
    }

    fn run_jobs(self: Rc<Self>, context: &mut Context) -> JsResult<()> {
        // What another thread sets to end the script (`ThreadSafeJSContext`).
        let stop = context.interrupt_flag();
        loop {
            // A job of native functions only may make the next one without end, and the engine
            // looks at the flag nowhere in it.
            let overdue = OVERDUE.get().is_some_and(|overdue| overdue());
            if !overdue && stop.load(Ordering::Relaxed) {
                // Taken out first: dropping a job must not find the queue borrowed.
                let dropped = std::mem::take(&mut *self.queue.borrow_mut());
                drop(dropped);
                return Ok(());
            }
            // The borrow ends before the job runs: a job enqueues more jobs.
            let job = self.queue.borrow_mut().pop_front();
            let Some(job) = job else {
                return Ok(());
            };
            match job {
                Queued::Promise(_) | Queued::Import(_) if overdue => continue,
                Queued::Promise(job) => run_promise_job(job, context)?,
                Queued::Generic(job) => {
                    if overdue {
                        stop.store(false, Ordering::Relaxed);
                    }
                    job.call(context)?;
                },
                // `HostModules` answers at once, so the job ends the first time it is polled.
                Queued::Import(job) => {
                    let context = RefCell::new(&mut *context);
                    let polled = pin!(job.call(&context))
                        .poll(&mut task::Context::from_waker(Waker::noop()));
                    match polled {
                        Poll::Ready(result) => {
                            result?;
                        },
                        Poll::Pending => {
                            panic!("the job executor of js::jobs runs no job that has to wait")
                        },
                    }
                },
            };
            self.ran.set(self.ran.get() + 1);
        }
    }
}

/// The module loader of a runtime. An `import()` goes to the host's [`ModuleHooks`]; without them it rejects with
/// a `TypeError`. Static imports never come here: the host loads a graph before it links it.
struct HostModules;

impl ModuleLoader for HostModules {
    async fn load_imported_module(
        self: Rc<Self>,
        _referrer: Referrer,
        _request: ModuleRequest,
        _context: &RefCell<&mut Context>,
    ) -> JsResult<Module> {
        Err(JsNativeError::typ()
            .with_message("modules are not supported")
            .into())
    }

    fn take_dynamic_import(
        self: Rc<Self>,
        referrer: &Referrer,
        request: &ModuleRequest,
        import: DynamicImport,
        context: &mut Context,
    ) -> Option<DynamicImport> {
        let Some(hooks) = module_hooks(context) else {
            return Some(import);
        };
        super::modules::offer_import(hooks, referrer, request, import, context)
    }

    fn init_import_meta(
        self: Rc<Self>,
        import_meta: &JsObject,
        module: &Module,
        context: &mut Context,
    ) {
        if let Some(hooks) = module_hooks(context) {
            super::modules::fill_import_meta(hooks, import_meta, module, context);
        }
    }
}

fn module_hooks(context: &Context) -> Option<ModuleHooks> {
    context
        .get_data::<RuntimeJobs>()
        .and_then(|jobs| jobs.module_hooks.get())
}

/// Keeps the host's [`ModuleHooks`] with the runtime.
pub(super) fn keep_module_hooks(cx: &mut JSContext, hooks: ModuleHooks) {
    runtime_jobs(cx).module_hooks.set(Some(hooks));
}

/// What script asks to compile from strings, as SpiderMonkey's `contentSecurityPolicyAllows` is told it.
pub struct StringsToCompile {
    /// `eval`, direct or not, or a function constructor.
    pub compilation_type: CompilationType,
    /// The parameters of a constructor; none for `eval`.
    pub parameter_strings: Vec<String>,
    /// The body of a constructor, or the text given to `eval`.
    pub body_string: String,
    /// The whole source text: `function anonymous(a\n) {\nbody\n}` for a constructor, the body for `eval`.
    pub code_string: String,
    /// For each parameter as script passed it, the object, or null if it is not one. Alive during the call.
    pub parameter_objects: Vec<*mut JSObject>,
    /// The body as script passed it, if it is an object; null if not. Alive during the call.
    pub body_object: *mut JSObject,
}

/// What the host said about compiling strings ([`check_compiled_strings_with`]).
#[derive(Clone, Copy)]
struct StringChecks {
    allows: fn(&mut JSContext, &StringsToCompile) -> bool,
    code_of: fn(&mut JSContext, *mut JSObject) -> Option<String>,
}

/// Has every `eval` and function constructor of the runtime ask `allows` before it compiles, and every `eval` of an
/// object ask `code_of` for the text that the object stands for (`None`: `eval` returns the object). Both are
/// called in the realm of the `eval` or the constructor. Where `allows` says no, or leaves an exception pending,
/// an `EvalError` is thrown and nothing is compiled.
///
/// # Panics
/// If the context is not a [`Runtime`](super::rust::Runtime)'s.
pub fn check_compiled_strings_with(
    cx: &mut JSContext,
    allows: fn(&mut JSContext, &StringsToCompile) -> bool,
    code_of: fn(&mut JSContext, *mut JSObject) -> Option<String>,
) {
    runtime_jobs(cx)
        .string_checks
        .set(Some(StringChecks { allows, code_of }));
}

fn string_checks(context: &Context) -> Option<StringChecks> {
    context
        .get_data::<RuntimeJobs>()
        .and_then(|jobs| jobs.string_checks.get())
}

/// How the host prepares to run the code of a job: HTML's settings objects, which the engine knows nothing of.
/// `script` has its settings stack behind these ([`settings_with`]).
#[derive(Clone, Copy)]
pub struct Settings {
    /// The global object of the incumbent settings object, or null. Asked when the engine records a callback
    /// (HostMakeJobCallback).
    pub incumbent: fn(&mut JSContext) -> *mut JSObject,
    /// HTML's "prepare to run script" and "clean up after running script" around `run`, with the global object
    /// of the realm of a promise job, which makes it the entry settings object.
    pub run_a_script: RunAround,
    /// HTML's "prepare to run a callback" and "clean up after running a callback" around `run`, with the
    /// global object that was incumbent when the callback was recorded (HostCallJobCallback).
    pub run_a_callback: RunAround,
}

/// Runs the closure between two steps of the host, for the settings object of the global object.
pub type RunAround = fn(&mut JSContext, *mut JSObject, &mut dyn FnMut(&mut JSContext));

/// Has every promise job of the runtime run as `settings` prepares it, and every callback that the engine
/// records keep the settings object that was incumbent then.
///
/// # Panics
/// If the context is not a [`Runtime`](super::rust::Runtime)'s.
pub fn settings_with(cx: &mut JSContext, settings: Settings) {
    runtime_jobs(cx).settings.set(Some(settings));
}

fn settings_of(context: &Context) -> Option<Settings> {
    context
        .get_data::<RuntimeJobs>()
        .and_then(|jobs| jobs.settings.get())
}

/// The `[[HostDefined]]` of a callback: the global object that was incumbent when it was recorded.
#[derive(Finalize, Trace, JsData)]
struct Incumbent(JsObject);

/// Runs a promise job as the host prepares it, if its realm is that of a DOM object's global.
fn run_promise_job(job: PromiseJob, context: &mut Context) -> JsResult<()> {
    // A job that names no realm runs in the current one.
    let realm = job
        .realm()
        .cloned()
        .unwrap_or_else(|| context.realm().clone());
    let global = settings_of(context).and_then(|settings| {
        // `Realm::global_object` is private to Boa: enter the realm, read the global, leave it.
        let left = context.enter_realm(realm);
        let global = context.global_object();
        context.enter_realm(left);
        super::dom::wrapper_world(&global).map(|_| (settings, global))
    });
    let Some((settings, global)) = global else {
        return job.call(context).map(drop);
    };
    let mut job = Some(job);
    let mut result = Ok(());
    in_native_function(context, |cx| {
        (settings.run_a_script)(cx, object_to_raw(&global), &mut |cx| {
            if let Some(job) = job.take() {
                result = job.call(&mut cx.state().ctx).map(drop);
            }
        });
    })?;
    result
}

/// The pointer of `value` if it is an object, and null if not.
fn object_of(value: &JsValue) -> *mut JSObject {
    value
        .as_object()
        .map_or(std::ptr::null_mut(), |object| object_to_raw(&object))
}

/// What the host's rejection hook was told.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    /// A promise was rejected with no handler.
    Reject,
    /// A handler was added to a promise that was rejected.
    Handle,
}

/// One call of the host's rejection hook: what happened, and the reason of the promise as text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rejection {
    /// What happened.
    pub operation: Operation,
    /// The reason that the promise was rejected with (`Error: boom`).
    pub reason: String,
}

/// What the rejection hook keeps for the host: what happened, the promise, and the global object of the realm
/// that was current. A promise of Boa does not say its realm, and when the host reads this no realm may be
/// entered (issue #1449).
type Tracked = (Operation, JsObject, JsObject);

/// Host hooks: the one that the unhandled rejections reach, which writes down what it was told, and the one that
/// makes the global object of a realm that is made for a DOM object (`MaybeUnreflectedDom::reflect_as_global`).
/// The other hooks are Boa's defaults.
#[derive(Default)]
pub struct Hooks {
    log: RefCell<Vec<Rejection>>,
    /// The promises that the hook was told about, with what it was told and the global of the realm it was told
    /// in, if the host asked for them ([`track_promises`]); `None` keeps nothing. Held by the collector's handles
    /// outside its heap, which roots them until the host takes them.
    tracked: RefCell<Option<Vec<Tracked>>>,
    /// The host's function that is called each time a promise was added to `tracked` ([`tell_of_promises`]).
    told: Cell<Option<fn(&mut JSContext)>>,
    /// The files of the classic scripts with muted errors that were compiled on this thread.
    muted: RefCell<HashSet<String>>,
    /// An empty script that stands for the last muted one: what code belongs to that is made from a string while no
    /// script is running and the host names no other ([`run_for`]).
    stand_in: RefCell<Option<ActiveRunnable>>,
    /// The script that the host names at this moment ([`run_for`]).
    named: RefCell<Option<ActiveRunnable>>,
    /// The realm that the context started in. The stand-in belongs to it, so that it keeps no window alive.
    first_realm: RefCell<Option<Realm>>,
    /// The DOM object that the next realm's global object is the wrapper of, set for the one call of
    /// `Context::create_realm` that `reflect_as_global` makes. Boa's hook has no argument for it.
    #[cfg(target_pointer_width = "64")]
    pub(crate) pending_global: RefCell<Option<super::dom::PendingGlobal>>,
    /// The window proxy that is to be the `this` of the realm that is being made for a `Window`'s global, until
    /// the hook has taken it (`MaybeUnreflectedDom::reflect_as_window_global`).
    #[cfg(target_pointer_width = "64")]
    pub(crate) window_this: RefCell<Option<JsObject>>,
    /// The proxy that the next window's realm is to have again (`js::dom::reuse_window_proxy`).
    #[cfg(target_pointer_width = "64")]
    pub(crate) reused_window_this: RefCell<Option<JsObject>>,
    /// The time zone that the host chose before the context was made, for `Date`.
    zone: Option<super::intl::HostZone>,
}

impl Hooks {
    /// Keeps a promise that the host is to be told of, and calls the host's function at once, as SpiderMonkey
    /// calls its tracker. Nothing if the host did not ask ([`track_promises`]).
    fn track(&self, context: &mut Context, operation: Operation, promise: JsObject) {
        {
            let mut tracked = self.tracked.borrow_mut();
            let Some(tracked) = tracked.as_mut() else {
                return;
            };
            tracked.push((operation, promise, context.global_object()));
        }
        if let Some(told) = self.told.get() {
            // An exception that the function leaves is not the script's, whose own stays as it was.
            let _ = in_native_function(context, told);
        }
    }

    /// Every call of the rejection hook, in order.
    #[must_use]
    pub fn log(&self) -> Vec<Rejection> {
        self.log.borrow().clone()
    }

    /// Every call of the rejection hook since the last time this was asked, in order.
    #[must_use]
    pub fn take_log(&self) -> Vec<Rejection> {
        std::mem::take(&mut *self.log.borrow_mut())
    }

    /// The reasons of the promises that were rejected and had no handler by the time of the
    /// last call (reasons are taken to be different from one another).
    #[must_use]
    pub fn unhandled(&self) -> Vec<String> {
        unhandled(&self.log.borrow())
    }
}

/// The reasons of the promises in `log` that were rejected and had no handler by the time of its last
/// entry (reasons are taken to be different from one another).
#[must_use]
pub fn unhandled(log: &[Rejection]) -> Vec<String> {
    log.iter()
        .enumerate()
        .filter(|(index, entry)| {
            entry.operation == Operation::Reject &&
                !log[*index..].iter().any(|later| {
                    later.operation == Operation::Handle && later.reason == entry.reason
                })
        })
        .map(|(_, entry)| entry.reason.clone())
        .collect()
}

impl HostHooks for Hooks {
    /// The offset of `Date`, in the zone that the host chose and that `Intl` uses; UTC, as `Intl`, if it chose
    /// none. Boa's own would read the system's zone files.
    fn local_timezone_offset_seconds(&self, unix_time_seconds: i64) -> i32 {
        self.zone
            .as_ref()
            .map_or(0, |zone| zone.offset_seconds(unix_time_seconds))
    }

    /// A `DOMException` is an error (Web IDL), for `Error.isError`.
    #[cfg(target_pointer_width = "64")]
    fn has_error_data(&self, object: &JsObject) -> bool {
        super::dom::is_error_wrapper(object)
    }

    /// The `stack` of a `DOMException`, which is none of the engine's errors.
    #[cfg(target_pointer_width = "64")]
    fn error_stack(&self, object: &JsObject) -> Option<StackTrace> {
        super::dom::error_stack(object).flatten()
    }

    /// A window proxy and a `Location` are given no private element (HTML's `HostEnsureCanAddPrivateElement`):
    /// their internal methods, and so the check between origins, would not see it.
    fn ensure_can_add_private_element(
        &self,
        object: &JsObject,
        context: &mut Context,
    ) -> JsResult<()> {
        #[cfg(target_pointer_width = "64")]
        if super::dom::is_window_guarded(object) {
            return Err(super::dom::window_type_error(
                context,
                "no private element can be added to this object",
            ));
        }
        #[cfg(not(target_pointer_width = "64"))]
        let _ = (object, context);
        Ok(())
    }

    /// The callback keeps the incumbent settings object of the time it was recorded.
    fn make_job_callback(&self, callback: JsFunction, context: &mut Context) -> JobCallback {
        let incumbent = settings_of(context)
            .and_then(|settings| in_native_function(context, settings.incumbent).ok())
            .and_then(NonNull::new)
            // SAFETY: the host gives a global object that it keeps alive.
            .map(|global| unsafe { object_from_raw(global) });
        match incumbent {
            Some(global) => JobCallback::new(callback, Incumbent(global)),
            None => JobCallback::new(callback, ()),
        }
    }

    fn call_job_callback(
        &self,
        job: &JobCallback,
        this: &JsValue,
        args: &[JsValue],
        context: &mut Context,
    ) -> JsResult<JsValue> {
        let incumbent = job.host_defined().downcast_ref::<Incumbent>();
        let (Some(settings), Some(Incumbent(global))) = (settings_of(context), incumbent) else {
            return job.callback().call(this, args, context);
        };
        let mut result = Ok(JsValue::undefined());
        in_native_function(context, |cx| {
            (settings.run_a_callback)(cx, object_to_raw(global), &mut |cx| {
                result = job.callback().call(this, args, &mut cx.state().ctx);
            });
        })?;
        result
    }

    /// The global object of a realm that `reflect_as_global` is making is the DOM object's wrapper; any other realm
    /// (the context's first, one that `JS_NewGlobalObject` makes) has Boa's own.
    #[cfg(target_pointer_width = "64")]
    fn create_global_object(&self, intrinsics: &Intrinsics) -> JsObject {
        match self.pending_global.borrow_mut().take() {
            Some(pending) => super::dom::global_object(intrinsics, pending),
            None => JsObject::with_object_proto(intrinsics),
        }
    }

    /// The `this` of the realm of a window's global is its window proxy (decision D3 of milestone 5); any other
    /// realm's is its global object.
    #[cfg(target_pointer_width = "64")]
    fn create_global_this(&self, _intrinsics: &Intrinsics) -> Option<JsObject> {
        self.window_this.borrow_mut().take()
    }

    fn ensure_can_compile_strings(
        &self,
        _realm: Realm,
        strings: &CompileStrings<'_>,
        context: &mut Context,
    ) -> JsResult<()> {
        let Some(checks) = string_checks(context) else {
            return Ok(());
        };
        let compilation_type = match strings.compilation_type {
            BoaCompilationType::DirectEval => CompilationType::DirectEval,
            BoaCompilationType::IndirectEval => CompilationType::IndirectEval,
            BoaCompilationType::Function => CompilationType::Function,
        };
        // A lone surrogate becomes U+FFFD, as where SpiderMonkey's build makes UTF-8 of these strings.
        let text = JsString::to_std_string_lossy;
        let asked = StringsToCompile {
            compilation_type,
            parameter_strings: strings.parameter_strings.iter().map(text).collect(),
            body_string: text(strings.body_string),
            code_string: text(strings.code_string),
            parameter_objects: strings.parameter_args.iter().map(object_of).collect(),
            body_object: object_of(strings.body_arg),
        };
        // An exception that the host leaves (a default policy that throws) is an `EvalError` too.
        match in_native_function(context, |cx| (checks.allows)(cx, &asked)) {
            Ok(true) => Ok(()),
            _ => {
                let sink = match compilation_type {
                    CompilationType::Function => "Function",
                    _ => "eval",
                };
                Err(JsNativeError::eval()
                    .with_message(format!("call to {sink}() blocked by CSP"))
                    .into())
            },
        }
    }

    fn get_code_for_eval(&self, argument: &JsObject, context: &mut Context) -> Option<JsString> {
        let checks = string_checks(context)?;
        let object = object_to_raw(argument);
        in_native_function(context, |cx| (checks.code_of)(cx, object))
            .ok()
            .flatten()
            .map(|code| JsString::from(code.as_str()))
    }

    fn promise_rejection_tracker(
        &self,
        promise: &JsObject<Promise>,
        operation: OperationType,
        context: &mut Context,
    ) {
        let reason = JsPromise::from_object(promise.clone().upcast())
            .ok()
            .and_then(|promise| match promise.state() {
                PromiseState::Rejected(reason) => Some(reason),
                _ => None,
            })
            .and_then(|reason| reason.to_string(context).ok())
            .map(|reason| reason.to_std_string_escaped())
            .unwrap_or_default();
        let operation = match operation {
            OperationType::Reject => Operation::Reject,
            OperationType::Handle => Operation::Handle,
        };
        self.log.borrow_mut().push(Rejection { operation, reason });
        let promise: JsObject = promise.clone().upcast();
        if operation == Operation::Handle {
            // A promise that a handler was added to after it was rejected is handled (`GetPromiseIsHandled`).
            super::script::promises::note_handled(context, &promise);
        }
        // Step 2 of HTML's `HostPromiseRejectionTracker`: nothing for a script with muted errors.
        if self.runs_muted(context) {
            return;
        }
        self.track(context, operation, promise);
    }
}

impl Hooks {
    /// From now on the host is not told of a promise that is rejected or handled while code of the script of
    /// `filename` is the innermost one running.
    pub(crate) fn mute(&self, context: &mut Context, filename: &str) {
        self.muted.borrow_mut().insert(filename.to_owned());
        let source = Source::from_bytes("").with_path(Path::new(filename));
        let realm = self.first_realm.borrow().clone();
        let script = Script::parse(source, realm, context).expect("an empty script parses");
        *self.stand_in.borrow_mut() = Some(ActiveRunnable::Script(script));
        self.set_fallback(context);
    }

    /// Whether code that belongs to the script of `path` has muted errors, or may have. `None` is code that belongs
    /// to no script: it counts as muted once a muted script was compiled on this thread.
    fn is_muted(&self, owner: Option<Option<&Path>>) -> bool {
        let muted = self.muted.borrow();
        !muted.is_empty() &&
            owner.is_none_or(|path| {
                path.and_then(Path::to_str)
                    .is_some_and(|path| muted.contains(path))
            })
    }

    /// Whether `error` was thrown by code that has muted errors, or may have: the rule of [`Hooks::runs_muted`],
    /// asked of the code that threw it, or that made the error object.
    ///
    /// No code threw it if the host called a function of the engine itself, as in `setTimeout(eval, 0, text)` with a
    /// text that does not parse: it then belongs to the script that the host names ([`run_for`]). With none named it
    /// is not muted, because the errors of a script that does not parse come this way too, and the host mutes those.
    pub(crate) fn threw_muted(&self, error: &JsError) -> bool {
        match error.thrown_by() {
            Some(ThrownBy::Nobody) => self.is_muted(None),
            Some(ThrownBy::Script(path)) => self.is_muted(Some(path.as_deref())),
            None => self
                .named
                .borrow()
                .as_ref()
                .is_some_and(|script| self.is_muted(Some(script.path()))),
        }
    }

    /// Tells the engine whose code a string is that is compiled while no script is running: the script that the host
    /// names, or else the stand-in for a muted one.
    fn set_fallback(&self, context: &mut Context) {
        let named = self.named.borrow().clone();
        context.set_fallback_script_or_module(named.or_else(|| self.stand_in.borrow().clone()));
    }

    /// Whether the code that is running has muted errors, or may have.
    ///
    /// The innermost call answers, by the script that its code belongs to (`CallFrame::script_or_module`): the
    /// code of `eval` and `new Function` belongs to the script that made it, also when another script calls it, and
    /// the engine gives a job the script that added it. A string that the host has compiled, as in
    /// `setTimeout(eval, 0, text)`, belongs to the script that the host names ([`run_for`]), or else to a muted one.
    /// Code that still belongs to none may be a muted script's: it counts as muted once one was compiled on this
    /// thread. The page is then told too little, never too much.
    fn runs_muted(&self, context: &Context) -> bool {
        context
            .stack_trace()
            .next()
            .is_some_and(|frame| self.is_muted(frame.script_or_module().map(ActiveRunnable::path)))
    }
}

/// The script or module that was running when the host was handed a callback ([`initiator`]), to be named while
/// the host calls it ([`run_for`]). One that is kept on the collector's heap must be traced.
#[derive(Clone, Default, Finalize, Trace)]
pub struct Initiator(Option<ActiveRunnable>);

/// The script or module that is running now: none if the host itself is.
///
/// Not a name of `mozjs`.
pub fn initiator(cx: &mut JSContext) -> Initiator {
    Initiator(cx.state().ctx.get_active_script_or_module())
}

/// Runs `run`, in which the host calls a callback that `initiator` handed to it. The callback may be `eval` or
/// `Function` itself, with a text to compile: that code belongs to `initiator`. With no initiator
/// (`Initiator::default`) it belongs to a muted script, if one was compiled on this thread, also inside an outer
/// call of this function. The script named before is named again afterwards.
///
/// Not a name of `mozjs`.
///
/// # Panics
/// If the context is not a [`Runtime`](super::rust::Runtime)'s.
pub fn run_for<R>(
    cx: &mut JSContext,
    initiator: &Initiator,
    run: impl FnOnce(&mut JSContext) -> R,
) -> R {
    let hooks = runtime_jobs(cx).hooks.clone();
    let before = hooks.named.replace(initiator.0.clone());
    hooks.set_fallback(&mut cx.state().ctx);
    let result = run(cx);
    hooks.named.replace(before);
    hooks.set_fallback(&mut cx.state().ctx);
    result
}

/// Starts keeping the promises that the rejection hook is told about, for [`take_tracked_promises`]
/// (`js::rust::rejections::track`).
///
/// # Panics
/// If the context is not a [`Runtime`](super::rust::Runtime)'s.
pub(crate) fn track_promises(cx: &mut JSContext) {
    let mut tracked = runtime_jobs(cx).hooks.tracked.borrow_mut();
    tracked.get_or_insert_with(Vec::new);
}

/// Has `told` called each time there is a promise more to take (`js::rust::rejections::tell`). It runs inside the
/// engine's call of the hook, in the realm of that moment.
///
/// # Panics
/// If the context is not a [`Runtime`](super::rust::Runtime)'s.
pub(crate) fn tell_of_promises(cx: &mut JSContext, told: fn(&mut JSContext)) {
    runtime_jobs(cx).hooks.told.set(Some(told));
}

/// What the rejection hook was told about promises since the last call, in order, if [`track_promises`] was
/// called.
///
/// # Panics
/// If the context is not a [`Runtime`](super::rust::Runtime)'s.
pub(crate) fn take_tracked_promises(cx: &mut JSContext) -> Vec<Tracked> {
    runtime_jobs(cx)
        .hooks
        .tracked
        .borrow_mut()
        .as_mut()
        .map(std::mem::take)
        .unwrap_or_default()
}

/// Tells the hook's record that a promise that was rejected got a handler by another way than the engine's
/// (`SetAnyPromiseIsHandled`), if the host asked for the promises: SpiderMonkey tells its tracker as well.
pub(crate) fn record_handled(ctx: &mut Context, promise: &JsObject) {
    if let Some(hooks) = ctx.get_data::<RuntimeJobs>().map(|jobs| jobs.hooks.clone()) {
        hooks.track(ctx, Operation::Handle, promise.clone());
    }
}

/// The executor and the hooks that a runtime's context was built with, in the context's host data.
pub(crate) struct RuntimeJobs {
    pub(crate) jobs: Rc<Jobs>,
    pub(crate) hooks: Rc<Hooks>,
    /// What the host does for `import()` and `import.meta` ([`ModuleHooks`]).
    module_hooks: Cell<Option<ModuleHooks>>,
    /// What decides what `eval` and the function constructors compile ([`check_compiled_strings_with`]).
    string_checks: Cell<Option<StringChecks>>,
    /// What the host does before the code of a job runs ([`settings_with`]).
    settings: Cell<Option<Settings>>,
}

impl RuntimeJobs {
    /// A context with a new executor and new hooks, which it keeps in its host data, and with no modules.
    pub(crate) fn context() -> Context {
        let jobs = Rc::new(Jobs::default());
        let hooks = Rc::new(Hooks {
            zone: super::intl::HostZone::chosen(),
            ..Hooks::default()
        });
        let (locale, time_zone) = super::intl::intl_defaults();
        let mut context = Context::builder()
            .default_locale(locale)
            .default_time_zone(time_zone)
            .host_hooks(hooks.clone())
            .job_executor(jobs.clone())
            .module_loader(Rc::new(HostModules))
            .build()
            .expect("a context");
        // A later page of the site finds it (`js::kept_scripts`).
        context.set_keep_what_is_read_once(true);
        *hooks.first_realm.borrow_mut() = Some(context.realm().clone());
        context.insert_data(RuntimeJobs {
            jobs,
            hooks,
            module_hooks: Cell::new(None),
            string_checks: Cell::new(None),
            settings: Cell::new(None),
        });
        context
    }
}

fn runtime_jobs(cx: &mut JSContext) -> &RuntimeJobs {
    cx.state()
        .ctx
        .get_data::<RuntimeJobs>()
        .expect("the context is a runtime's, which has a job executor of js::jobs")
}

/// The host hooks of a context that a runtime made, if it is one.
pub(crate) fn hooks_of(ctx: &Context) -> Option<Rc<Hooks>> {
    ctx.get_data::<RuntimeJobs>().map(|jobs| jobs.hooks.clone())
}

/// A `WeakMap` for the context's data. It belongs to the first realm, so that it keeps no window alive.
pub(crate) fn weak_map(ctx: &mut Context) -> JsWeakMap {
    let first = hooks_of(ctx).and_then(|hooks| hooks.first_realm.borrow().clone());
    let Some(first) = first else {
        return JsWeakMap::new(ctx);
    };
    let current = ctx.enter_realm(first);
    let map = JsWeakMap::new(ctx);
    ctx.enter_realm(current);
    map
}

/// Runs the jobs that are queued, and the jobs that they queue, in order, as the page's microtask
/// checkpoint does. Returns false, with the job's exception pending, if a job throws; the jobs after it
/// stay queued.
///
/// # Panics
/// If the context is not a [`Runtime`](super::rust::Runtime)'s.
pub fn run_jobs(cx: &mut JSContext) -> bool {
    let result = cx.state().ctx.run_jobs();
    // A Rust panic that a native function of the DOM caught goes on here, as after `evaluate_script`.
    super::panic::maybe_resume_unwind();
    match result {
        Ok(()) => true,
        Err(error) => {
            super::value::set_pending(cx, error);
            false
        },
    }
}

/// The `FinalizationRegistry`s that have something to clean up since the collector last ran, each with the global
/// object of its realm: HostEnqueueFinalizationRegistryCleanupJob, which the engine cannot call from the middle of a
/// collection. The host queues a task for each, which calls [`run_cleanup`] with the number. A registry is given once
/// until it has been cleaned up; one that the host never cleans up stays as it is, which ECMAScript allows.
///
/// # Panics
/// If the context is not a [`Runtime`](super::rust::Runtime)'s.
#[must_use]
pub fn take_ready_cleanups(cx: &mut JSContext) -> Vec<(u64, Box<Heap<*mut JSObject>>)> {
    let jobs = runtime_jobs(cx).jobs.clone();
    let mut ready = Vec::new();
    {
        let mut cleanups = jobs.cleanups.borrow_mut();
        cleanups.retain(|cleanup| !cleanup.job.is_dead());
        for cleanup in cleanups.iter_mut() {
            if !cleanup.given &&
                cleanup.job.is_ready() &&
                let Some(realm) = cleanup.job.realm()
            {
                cleanup.given = true;
                ready.push((cleanup.id, realm));
            }
        }
    }
    let ctx = &mut cx.state().ctx;
    ready
        .into_iter()
        .map(|(id, realm)| {
            // `Realm::global_object` is private to Boa: enter the realm, read the global, leave it.
            let left = ctx.enter_realm(realm);
            let global = ctx.global_object();
            ctx.enter_realm(left);
            (id, Heap::boxed(object_to_raw(&global)))
        })
        .collect()
}

/// The callback of the registry that [`take_ready_cleanups`] gave as `id`, or `None` if the registry has been
/// collected since.
///
/// # Panics
/// If the context is not a [`Runtime`](super::rust::Runtime)'s.
#[must_use]
pub fn cleanup_callback(cx: &mut JSContext, id: u64) -> Option<Box<Heap<*mut JSObject>>> {
    let jobs = runtime_jobs(cx).jobs.clone();
    let cleanups = jobs.cleanups.borrow();
    let cleanup = cleanups.iter().find(|cleanup| cleanup.id == id)?;
    let callback = cleanup.job.callback()?;
    Some(Heap::boxed(object_to_raw(&callback)))
}

/// CleanupFinalizationRegistry of the registry that [`take_ready_cleanups`] gave as `id`: its callback is called for
/// each object that was collected. Returns false, with the exception pending, if a call throws; the objects after that
/// one are left for a task of their own, for which the registry is ready at once. Nothing is done if the registry has
/// been collected since.
///
/// # Panics
/// If the context is not a [`Runtime`](super::rust::Runtime)'s.
pub fn run_cleanup(cx: &mut JSContext, id: u64) -> bool {
    let jobs = runtime_jobs(cx).jobs.clone();
    let cleanup = {
        let mut cleanups = jobs.cleanups.borrow_mut();
        let position = cleanups.iter().position(|cleanup| cleanup.id == id);
        position.map(|position| cleanups.remove(position))
    };
    let Some(cleanup) = cleanup else {
        return true;
    };
    // The borrow has ended: the job enqueues itself again.
    let result = cleanup.job.run(&mut cx.state().ctx);
    // As in `run_jobs`.
    super::panic::maybe_resume_unwind();
    match result {
        Ok(()) => true,
        Err(error) => {
            super::value::set_pending(cx, error);
            false
        },
    }
}

/// The number of jobs that are queued.
///
/// # Panics
/// If the context is not a [`Runtime`](super::rust::Runtime)'s.
pub fn pending_jobs(cx: &mut JSContext) -> usize {
    runtime_jobs(cx).jobs.pending()
}

/// What the rejection hook of the runtime was told since the last call, in order.
///
/// # Panics
/// If the context is not a [`Runtime`](super::rust::Runtime)'s.
pub fn take_rejections(cx: &mut JSContext) -> Vec<Rejection> {
    runtime_jobs(cx).hooks.take_log()
}
