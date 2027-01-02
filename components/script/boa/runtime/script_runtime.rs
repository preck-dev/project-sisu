// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `runtime/script_runtime.rs` on Boa (issue 4 of `docs/design/boa-swap/milestone-4.md`): the runtime of a script
//! thread, whose own file keeps SpiderMonkey's text and gates what is SpiderMonkey's.
//!
//! **One `Runtime` is one Boa `Context` and one heap.** `js::rust::Runtime::new` makes the context with the job
//! executor and the rejection hook of `js::jobs`, and `boa_gc` has one heap for each thread, so the heap is the
//! thread's own. A worker's runtime (`new_with_parent`) is the same on its own thread: what it shares with its
//! parent is the engine, which `ParentRuntime` carries (`js::rust`, in `preck/js/src/boa/script/runtime.rs`).
//!
//! # What `Runtime::new` of SpiderMonkey does, and what replaces each step
//!
//! | `new_with_parent` of SpiderMonkey | On Boa |
//! | --- | --- |
//! | `RustRuntime::new(handle)`, `create_with_parent(parent)` | `js::rust::Runtime::new(handle)`, with the handle of the engine that the parent's `ParentRuntime` carries or the process's. |
//! | `JS_AddExtraGCRootsTracer(trace_rust_roots)`: the roots of `ScriptThread`, of `trace_roots`, of the promise table (`trace_refcounted_objects`) and of `settings_stack::trace` | **None.** Boa finds its roots by counting: a handle outside the heap is one. `trace_roots`, the list of rooted objects, is not there on Boa (`script-bindings-memory.md`, section 1), the tables hold handles, and the settings stack holds `Dom`s. `runtime_is_alive` still says when the thread's tables are gone. |
//! | `JS_SetSecurityCallbacks(SECURITY_CALLBACKS)` | `subsumes`: **none**: Boa has no compartments, and the principals are in the realm's host data (issue 5). `contentSecurityPolicyAllows` and `codeForEvalGets`: [`content_security_policy_allows`] and [`code_for_eval_gets`], which the stand-in's host hooks call when script compiles a string (`eval`, `Function`): `js::jobs::check_compiled_strings_with`. WebAssembly is milestone 8's. |
//! | `JS_InitDestroyPrincipalsCallback`, `JS_InitReadPrincipalsCallback` | **None**: principals in a structured clone are milestone 6d's, and a principal that a realm holds is dropped with the realm. |
//! | `JS_SetGCCallback(debug_gc_callback)` (`thread_state::IN_GC`, debug) | **None.** `during_gc_collection` asks the collector (`js::gc::collection_in_progress`), which is what the assertions that `IN_GC` served ask. |
//! | `SetGCSliceCallback(gc_slice_callback)` (`--debug gc-profile`) | **None**: Boa's collector is one stop-the-world pass without slices, so there is no slice to report. |
//! | `SetDOMCallbacks(DOM_CALLBACKS)`, `SetPreserveWrapperCallbacks` | **None**: a DOM object's wrapper is made, kept and freed by the collector with the object (milestone 2, `dom-wrappers.md`), so there is no class to ask and no wrapper to preserve. |
//! | `SetUpEventLoopDispatch(dispatch_to_event_loop)` (the engine runs a task on the event loop: the end of a stream that WebAssembly compiles) | **None**: Boa does nothing off the thread; WebAssembly is Wasmtime's (milestone 8). `RuntimeCallbackData` goes with it. |
//! | `InitConsumeStreamCallback(consume_stream, report_stream_error)` | **None**: `WebAssembly.compileStreaming` is milestone 8's. [`StreamConsumer`] is here because `trace.rs` names the type. |
//! | `JobQueue::new()`, `set_on_context`, `SetPromiseRejectionTrackerCallback(promise_rejection_tracker)` | The executor and the rejection hook that the context was made with (`js::jobs`): a job queue that [`job_queue`](super::job_queue) runs at a microtask checkpoint, and a hook that writes down what the engine tells the host about rejected promises. The promises it is told about are read into the global's state at once (`start_rejection_tracker`: issue 8, `boa/promise`). |
//! | `RegisterScriptEnvironmentPreparer(invoke_script_environment_preparer)` (the engine runs a Rust closure in a script's settings) | **None**: Boa calls into Rust only from native functions, which are given the context and whose caller entered the settings (`run_a_script`). |
//! | `EnsureModuleHooksInitialized` | `js::modules::set_module_hooks`: `import()` and `import.meta` (`boa/scripting/modules.rs`). |
//! | `set_gc_zeal_options` (`debugmozjs`) | `js_mem_gc_zeal_level` above 0 in a debug build: the collector collects at every allocation (`js::dom::collect_at_every_allocation`, milestone 2). SpiderMonkey's frequency has no counterpart: it is every allocation or none. |
//! | `ContextOptionsRef`: asm.js, WebAssembly, `asyncStackCaptureDebuggeeOnly` | **None**: Boa has no asm.js; WebAssembly is Wasmtime's (milestone 8); async stacks are for the debugger, which is not built on Boa (D7). |
//! | `JS_SetGlobalJitCompilerOption`, `JS_SetOffthreadIonCompilationEnabled`, `SetProcessBuildIdOp`, `DisableJitBackend` | **None**: Boa has no JIT and no machine code. |
//! | `JS_SetGCParameter`: `js_mem_max` (`JSGC_MAX_BYTES`) | **None**: Boa's heap has no limit. |
//! | `JS_SetGCParameter`: incremental, per zone, compacting, the slice budget | **None**: Boa's collector is not incremental, has no zones, and does not move objects. |
//! | `JS_SetGCParameter`: the heap-growth parameters (`js_mem_gc_high_frequency_*`, `js_mem_gc_low_frequency_heap_growth`), the empty chunks, the malloc and urgent thresholds | **None**: Boa has one growth rule (a collection that the allocator started sets the next threshold to three times the live bytes, at most 64 MiB above them and at least 16 MiB) and a threshold of 16 MiB to start with, which `boa_gc::control` can change and no preference of Servo's names. |
//! | the native stack quota that `js::rust::Runtime::new` of `mozjs` sets (6 MiB) | The value stack and the depth of calls: `js::rust::limits::apply`. |
//!
//! What the runtime lacks on Boa that SpiderMonkey's has, as the memory reporter shows it: see [`get_reports`].

use std::collections::HashSet;
use std::ops::{Deref, DerefMut};
use std::rc::Weak;

use js::context::JSContext;
use js::jobs::StringsToCompile;
use js::jsapi::JSObject;
use js::jsval::{ObjectValue, UndefinedValue};
use js::realm::CurrentRealm;
/// Boa's runtimes are never left behind, so a worker's needs no more than the engine.
pub(crate) use js::rust::ParentRuntime as ParentOfWorker;
use js::rust::{ParentRuntime, Runtime as RustRuntime, ThreadSafeJSContext, heap, limits};
use malloc_size_of::MallocSizeOfOps;
use malloc_size_of_derive::MallocSizeOf;
use profile_traits::mem::{Report, ReportKind};
use profile_traits::path;
use script_bindings::reflector::DomObject;
use script_bindings::script_runtime::mark_runtime_dead;
use script_bindings::settings_stack::{run_a_callback, run_a_script};
use servo_config::pref;

use crate::boa::isolated_world::allows_strings;
use crate::boa::promise::start_rejection_tracker;
use crate::boa::scripting::modules::MODULE_HOOKS;
use crate::dom::bindings::codegen::UnionTypes::TrustedScriptOrString;
use crate::dom::bindings::conversions::root_from_object;
use crate::dom::bindings::refcounted::LivePromiseReferences;
use crate::dom::bindings::root::DomRoot;
use crate::dom::bindings::str::DOMString;
use crate::dom::globalscope::GlobalScope;
use crate::dom::trustedtypes::trustedscript::TrustedScript;
use crate::engine::handle::current_js_engine_handle;
use crate::messaging::ScriptEventLoopSender;
use crate::runtime::job_queue::{JobQueue, job_queue_clear};
use crate::{DomTypeHolder, ScriptThread};

/// What `RuntimeCallbackData` of SpiderMonkey's was for, the engine's callbacks that reach the script thread, has no
/// use on Boa (see the table above): so the runtime is the engine's runtime and the queue's place.
#[derive(JSTraceable, MallocSizeOf)]
pub(crate) struct Runtime {
    #[no_trace]
    #[ignore_malloc_size_of = "Type from the stand-in"]
    rt: RustRuntime,
    job_queue: JobQueue,
}

impl Runtime {
    /// Create a new runtime, optionally with the given [`ScriptEventLoopSender`] for networking.
    ///
    /// # Safety
    ///
    /// As on SpiderMonkey: if panicking does not abort the program, any threads with child runtimes will continue
    /// executing after the thread with the parent runtime panics.
    #[expect(unsafe_code)]
    pub(crate) fn new(main_thread_sender: Option<ScriptEventLoopSender>) -> Runtime {
        unsafe { Self::new_with_parent(None, main_thread_sender) }
    }

    /// ## Safety
    /// - only one `JSContext` can exist on the thread at a time (see note in [JSContext::from_ptr])
    /// - the `JSContext` must not outlive the `Runtime`
    #[expect(unsafe_code)]
    pub(crate) unsafe fn cx(&self) -> JSContext {
        unsafe { JSContext::from_ptr(RustRuntime::get().unwrap()) }
    }

    /// Create a new runtime, optionally with the given [`ParentRuntime`] and [`ScriptEventLoopSender`] for
    /// networking. The settings are the ones that Boa has a counterpart for: the limits of the stack
    /// (`js::rust::limits`) and, in a debug build, the collector's stress mode of `js_mem_gc_zeal_level`.
    ///
    /// # Safety
    ///
    /// The `parent` carries the engine's handle, which must be of an engine that is running. (On SpiderMonkey the
    /// parent's runtime must be valid in memory; Boa shares no memory with the parent.)
    #[expect(unsafe_code)]
    pub(crate) unsafe fn new_with_parent(
        parent: Option<ParentRuntime>,
        _script_event_loop_sender: Option<ScriptEventLoopSender>,
    ) -> Runtime {
        let engine = match parent {
            Some(parent) => parent.into_engine_handle(),
            None => current_js_engine_handle(),
        };
        let mut rt = RustRuntime::new(engine);
        let job_queue = JobQueue::new();
        let cx = rt.cx();
        job_queue.set_on_context(cx);
        // `SetPromiseRejectionTrackerCallback`: the hook keeps the promises it is told about, and the checkpoint
        // reads them (issue 8, `boa/promise`).
        start_rejection_tracker(cx);
        js::modules::set_module_hooks(cx, MODULE_HOOKS);
        // `JS_SetSecurityCallbacks`: what `eval` and `Function` may compile.
        js::jobs::check_compiled_strings_with(
            cx,
            content_security_policy_allows,
            code_for_eval_gets,
        );
        // HTML's settings objects around a promise job, and the incumbent one of a callback the engine keeps.
        js::jobs::settings_with(
            cx,
            js::jobs::Settings {
                incumbent: incumbent_settings,
                run_a_script: run_in_entry_settings,
                run_a_callback: run_in_incumbent_settings,
            },
        );
        limits::apply(cx);
        // SpiderMonkey's `set_gc_zeal_options`, with `debugmozjs`.
        if cfg!(debug_assertions) && pref!(js_mem_gc_zeal_level) > 0 {
            js::dom::collect_at_every_allocation(true);
        }
        Runtime { rt, job_queue }
    }

    /// SpiderMonkey's `Runtime` keeps the script thread for `trace_rust_roots`, which Boa has no counterpart for.
    pub(crate) fn set_script_thread(&mut self, _script_thread: Weak<ScriptThread>) {}

    /// The part of the runtime that other threads may hold, for interrupting script (milestone 7's).
    pub(crate) fn thread_safe_js_context(&self) -> ThreadSafeJSContext {
        ThreadSafeJSContext::current()
    }

    /// What a child runtime on another thread (a worker's) is started from.
    pub(crate) fn prepare_for_new_child(&self) -> ParentRuntime {
        ParentRuntime::new(current_js_engine_handle())
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        // Clear our main microtask_queue.
        job_queue_clear(self.rt.cx_no_gc());

        LivePromiseReferences::destruct();
        script_bindings::refcounted::LiveDOMReferences::destruct();
        mark_runtime_dead();
    }
}

impl Deref for Runtime {
    type Target = RustRuntime;
    fn deref(&self) -> &RustRuntime {
        &self.rt
    }
}

impl DerefMut for Runtime {
    fn deref_mut(&mut self) -> &mut RustRuntime {
        &mut self.rt
    }
}

/// The sizes of the DOM objects of each global, which SpiderMonkey's memory reporter collects by walking the heap
/// with a callback that asks for each object's size. Boa has no such walk (see [`get_reports`]), so nothing is kept.
#[derive(Default)]
pub(crate) struct PerGlobalInterfaceSizes;

/// The memory of one DOM object, for the document's report (`Document::collect_reports`).
///
/// **Boa: 0.** SpiderMonkey reads the object's class to find the function that measures the Rust object behind the
/// wrapper (`DOMClass::malloc_size_of`). A wrapper on Boa has no class, and nothing yet maps it to a measuring
/// function of its type (the generated glue would have to write one for each interface); the Rust objects are in the
/// collector's heap, whose total [`get_reports`] gives.
pub(crate) fn compute_size(
    _obj: *mut JSObject,
    _ops: &mut MallocSizeOfOps,
    _ignored: &HashSet<*const JSObject>,
    _per_global_interface_sizes: Option<&mut PerGlobalInterfaceSizes>,
) -> usize {
    0
}

/// The figures of the thread's heap for `about:memory`.
///
/// SpiderMonkey's report has the Rust objects behind each interface of each global (`dom/out-of-tree`) and the
/// engine's heap in six figures (`CollectServoSizes`). Boa's has what the collector counts: **the bytes allocated
/// in the heap of the thread**, as `boa-heap`, as `ExplicitJemallocHeapSize` (the collector allocates through
/// Rust's global allocator, which is jemalloc in the default build and in the Boa build, so the bytes are on that
/// heap and not on the system's). That includes the DOM objects, which are in the heap. What it **lacks**, and the
/// report does not claim:
///
/// - the split of the heap by interface and by global (`dom/out-of-tree`): see [`compute_size`];
/// - what values own outside the heap (the buffers of arrays, strings, vectors in a struct), which the collector
///   does not count unless something added it (`boa_gc::external_memory`);
/// - the unused, admin and decommitted parts of the heap, and the memory outside it (`nonHeap`): Boa's heap is not
///   in chunks of its own.
///
/// A figure for the heap by interface needs a size function for each wrapped type, from the generated code; if one
/// is wanted, that is a follow-up. If Boa's own heap needs a figure that `boa_gc` does not give, it is proposed as a
/// topic of the fork of its own.
pub(crate) fn get_reports(
    _cx: &mut JSContext,
    path_seg: String,
    _ops: &mut MallocSizeOfOps,
    _already_computed_objects: HashSet<*const JSObject>,
) -> Vec<Report> {
    vec![Report {
        path: path![path_seg, "js", "boa-heap"],
        kind: ReportKind::ExplicitJemallocHeapSize,
        size: heap::bytes_allocated(),
    }]
}

/// The consumer of a stream that WebAssembly compiles. WebAssembly is Wasmtime's, from milestone 8; the type is here
/// because `trace.rs` says that it has nothing to trace.
pub(crate) struct StreamConsumer;

/// The global object of the incumbent settings object, for a callback that the engine records (the stand-in's
/// `HostMakeJobCallback`). SpiderMonkey asks through `get_host_defined_global`.
fn incumbent_settings(_cx: &mut JSContext) -> *mut JSObject {
    GlobalScope::incumbent().map_or(std::ptr::null_mut(), |global| {
        global.reflector().get_jsobject().get()
    })
}

/// "Prepare to run script" around a promise job, with the global of the job's realm: the entry settings object.
#[expect(unsafe_code)]
fn run_in_entry_settings(
    cx: &mut JSContext,
    global: *mut JSObject,
    run: &mut dyn FnMut(&mut JSContext),
) {
    // SAFETY: the stand-in gives the global object of a realm of a DOM object, which is alive.
    let global = unsafe { GlobalScope::from_object(global) };
    run_a_script::<DomTypeHolder, _, _>(cx, &global, |cx| run(cx));
}

/// "Prepare to run a callback" around a callback that the engine calls, with the global that was incumbent when it
/// recorded the callback.
#[expect(unsafe_code)]
fn run_in_incumbent_settings(
    cx: &mut JSContext,
    global: *mut JSObject,
    run: &mut dyn FnMut(&mut JSContext),
) {
    // SAFETY: the stand-in keeps the global object that `incumbent_settings` gave.
    let global = unsafe { GlobalScope::from_object(global) };
    run_a_callback::<DomTypeHolder, _>(&global, || run(cx));
}

/// Whether a script may compile a string (`eval`, `Function`) in the current realm: the content security policy's
/// check, and the one of Trusted Types (`can_compile_string_with_trusted_type`). What SpiderMonkey asks through
/// `JSSecurityCallbacks`; Boa's hook is `HostHooks::ensure_can_compile_strings`, which the stand-in passes on here
/// (`js::jobs::check_compiled_strings_with`). The refusal is reported to the global, and the hook throws.
fn content_security_policy_allows(cx: &mut JSContext, strings: &StringsToCompile) -> bool {
    // An isolated world has a policy of its own, and what the page asks of trusted types is not for it.
    if let Some(allowed) = allows_strings(cx, &strings.code_string) {
        return allowed;
    }
    let mut realm = CurrentRealm::assert(cx);
    let global = GlobalScope::from_current_realm(&mut realm);
    let cx: &mut JSContext = &mut realm;
    // If we don't have any CSP checks to run, short-circuit all logic here
    if global.call_on_csp_list(|csp_list| csp_list.is_none()) {
        return true;
    }

    // Only whether a parameter is a `TrustedScript` matters; its string is in `parameter_strings`.
    let parameter_args = strings
        .parameter_objects
        .iter()
        .map(|&object| match trusted_script(cx, object) {
            Some(script) => TrustedScriptOrString::TrustedScript(script),
            None => TrustedScriptOrString::String(DOMString::new()),
        })
        .collect();
    // What is not an object is no `TrustedScript`, so `undefined` stands for all of it.
    rooted!(&in(cx) let mut body_arg = UndefinedValue());
    if !strings.body_object.is_null() {
        body_arg.set(ObjectValue(strings.body_object));
    }

    TrustedScript::can_compile_string_with_trusted_type(
        cx,
        &global,
        DOMString::from(strings.code_string.clone()),
        strings.compilation_type,
        strings
            .parameter_strings
            .iter()
            .map(|parameter| DOMString::from(parameter.clone()))
            .collect(),
        DOMString::from(strings.body_string.clone()),
        parameter_args,
        body_arg.handle(),
    )
}

/// The `TrustedScript` that `object` is, if it is one.
#[expect(unsafe_code)]
fn trusted_script(cx: &mut JSContext, object: *mut JSObject) -> Option<DomRoot<TrustedScript>> {
    if object.is_null() {
        return None;
    }
    // SAFETY: the caller's object is alive during the call of the hook.
    unsafe { root_from_object::<TrustedScript>(cx, object) }.ok()
}

/// The string that `eval` is given when its argument is a `TrustedScript` (its data).
fn code_for_eval_gets(cx: &mut JSContext, code: *mut JSObject) -> Option<String> {
    trusted_script(cx, code).map(|script| String::from(&*script.data().str()))
}
