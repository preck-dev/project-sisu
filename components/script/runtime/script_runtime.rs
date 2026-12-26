/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The script runtime contains common traits and structs commonly used by the
//! script thread, the dom, and the worker threads.

#![expect(dead_code)]

#[cfg(feature = "spidermonkey")]
use std::cell::{Cell, LazyCell};
#[cfg(feature = "spidermonkey")]
use std::collections::{HashMap, HashSet};
use std::ffi::CStr;
#[cfg(feature = "spidermonkey")]
use std::ffi::CString;
#[cfg(feature = "spidermonkey")]
use std::io::{Write, stdout};
#[cfg(feature = "spidermonkey")]
use std::ops::{Deref, DerefMut};
#[cfg(feature = "spidermonkey")]
use std::os::raw::c_void;
#[cfg(feature = "spidermonkey")]
use std::ptr::NonNull;
#[cfg(feature = "spidermonkey")]
use std::rc::{Rc, Weak};
#[cfg(feature = "spidermonkey")]
use std::sync::Arc;
#[cfg(feature = "spidermonkey")]
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(feature = "spidermonkey")]
use std::thread;
#[cfg(feature = "spidermonkey")]
use std::time::Instant;
#[cfg(feature = "spidermonkey")]
use std::{os, ptr};

use background_hang_monitor_api::ScriptHangAnnotation;
use js::context::JSContext;
#[cfg(feature = "spidermonkey")]
use js::gc::StackGCVector;
#[cfg(feature = "spidermonkey")]
use js::glue::{
    DispatchablePointer, RUST_js_GetErrorMessage, RegisterScriptEnvironmentPreparer,
    RunScriptEnvironmentPreparerClosure, SetBuildId, StreamConsumerConsumeChunk,
    StreamConsumerNoteResponseURLs, StreamConsumerStreamEnd, StreamConsumerStreamError,
};
#[cfg(feature = "spidermonkey")]
use js::jsapi::{
    AsmJSOption, BuildIdCharVector, CompilationType, Dispatchable_MaybeShuttingDown, GCDescription,
    GCOptions, GCProgress, GCReason, Handle as RawHandle, HandleObject, HandleString,
    HandleValue as RawHandleValue, Heap, JSContext as RawJSContext, JSErrNum, JSGCParamKey,
    JSGCStatus, JSJitCompilerOption, JSObject, JSSecurityCallbacks, JSString, JSTracer, MimeType,
    MutableHandleString, PromiseRejectionHandlingState, RuntimeCode,
    ScriptEnvironmentPreparer_Closure, SetProcessBuildIdOp, StreamConsumer as JSStreamConsumer,
};
#[cfg(feature = "spidermonkey")]
use js::jsval::JSVal;
use js::jsval::UndefinedValue;
#[cfg(feature = "spidermonkey")]
use js::panic::wrap_panic;
#[cfg(feature = "spidermonkey")]
use js::realm::CurrentRealm;
// `ThreadSafeJSContext` is `js::rust`'s on both engines; Boa's is the one that `js::rust` gives (`preck/js/src/boa/script/runtime.rs`).
pub(crate) use js::rust::ThreadSafeJSContext;
use js::rust::wrappers2::JS_GetPromiseResult;
#[cfg(feature = "spidermonkey")]
use js::rust::wrappers2::{
    CollectServoSizes, ContextOptionsRef, DispatchableRun, InitConsumeStreamCallback,
    JS_AddExtraGCRootsTracer, JS_InitDestroyPrincipalsCallback, JS_InitReadPrincipalsCallback,
    JS_NewStringCopyUTF8N, JS_SetGCCallback, JS_SetGCParameter, JS_SetGlobalJitCompilerOption,
    JS_SetOffthreadIonCompilationEnabled, JS_SetSecurityCallbacks, SetDOMCallbacks,
    SetGCSliceCallback, SetPreserveWrapperCallbacks, SetPromiseRejectionTrackerCallback,
    SetUpEventLoopDispatch,
};
use js::rust::{Handle, IntoHandle};
#[cfg(feature = "spidermonkey")]
use js::rust::{
    HandleObject as RustHandleObject, HandleValue, ParentRuntime, Runtime as RustRuntime, Trace,
};
#[cfg(feature = "spidermonkey")]
use malloc_size_of::MallocSizeOfOps;
#[cfg(feature = "spidermonkey")]
use malloc_size_of_derive::MallocSizeOf;
#[cfg(feature = "spidermonkey")]
use profile_traits::mem::{Report, ReportKind};
#[cfg(feature = "spidermonkey")]
use profile_traits::path;
use profile_traits::time::ProfilerCategory;
#[cfg(feature = "spidermonkey")]
use script_bindings::cell::DomRefCell;
use script_bindings::reflector::DomObject;
#[cfg(feature = "spidermonkey")]
use script_bindings::script_runtime::{mark_runtime_dead, runtime_is_alive, temp_cx};
use script_bindings::settings_stack::run_a_script;
#[cfg(feature = "spidermonkey")]
use servo_config::opts::{self, DiagnosticsLoggingOption};
#[cfg(feature = "spidermonkey")]
use servo_config::pref;
#[cfg(feature = "spidermonkey")]
use servo_url::ServoUrl;
#[cfg(feature = "spidermonkey")]
use style::thread_state::{self, ThreadState};

use crate::DomTypeHolder;
#[cfg(feature = "spidermonkey")]
use crate::ScriptThread;
// The runtime of the script thread on Boa, and the figures it reports, are in `boa/runtime/script_runtime.rs`
// (milestone 4, issue 4); everything above and below that is gated to SpiderMonkey is its callbacks, which
// the file lists one by one with what replaces each.
#[cfg(not(feature = "spidermonkey"))]
pub(crate) use crate::boa::runtime::script_runtime::{
    ParentOfWorker, PerGlobalInterfaceSizes, Runtime, StreamConsumer, compute_size, get_reports,
};
#[cfg(feature = "spidermonkey")]
use crate::dom::bindings::codegen::Bindings::ResponseBinding::Response_Binding::ResponseMethods;
#[cfg(feature = "spidermonkey")]
use crate::dom::bindings::codegen::Bindings::ResponseBinding::ResponseType as DOMResponseType;
#[cfg(feature = "spidermonkey")]
use crate::dom::bindings::codegen::UnionTypes::TrustedScriptOrString;
#[cfg(feature = "spidermonkey")]
use crate::dom::bindings::conversions::{
    get_dom_class, private_from_object, root_from_handleobject, root_from_object,
};
#[cfg(feature = "spidermonkey")]
use crate::dom::bindings::error::{Error, report_pending_exception, throw_dom_exception};
use crate::dom::bindings::inheritance::Castable;
#[cfg(feature = "spidermonkey")]
use crate::dom::bindings::refcounted::{LivePromiseReferences, trace_refcounted_objects};
use crate::dom::bindings::refcounted::{Trusted, TrustedPromise};
use crate::dom::bindings::reflector::DomGlobal;
#[cfg(feature = "spidermonkey")]
use crate::dom::bindings::root::trace_roots;
#[cfg(feature = "spidermonkey")]
use crate::dom::bindings::str::DOMString;
#[cfg(feature = "spidermonkey")]
use crate::dom::bindings::utils::DOM_CALLBACKS;
#[cfg(feature = "spidermonkey")]
use crate::dom::bindings::{principals, settings_stack};
use crate::dom::console::{Console, stringify_handle_value};
#[cfg(feature = "spidermonkey")]
use crate::dom::csp::CspReporting;
use crate::dom::event::{Event, EventBubbles, EventCancelable};
use crate::dom::eventtarget::EventTarget;
use crate::dom::globalscope::GlobalScope;
use crate::dom::promise::Promise;
use crate::dom::promiserejectionevent::PromiseRejectionEvent;
#[cfg(feature = "spidermonkey")]
use crate::dom::response::Response;
#[cfg(feature = "spidermonkey")]
use crate::dom::trustedtypes::trustedscript::TrustedScript;
#[cfg(feature = "spidermonkey")]
use crate::dom::window::Window;
#[cfg(feature = "spidermonkey")]
use crate::engine::handle::{CountedRuntime, leave_runtime};
#[cfg(feature = "spidermonkey")]
use crate::fetch::body::BodyMixin;
#[cfg(feature = "spidermonkey")]
use crate::messaging::{CommonScriptMsg, ScriptEventLoopSender};
#[cfg(feature = "spidermonkey")]
use crate::realms::enter_auto_realm;
#[cfg(feature = "spidermonkey")]
use crate::runtime::job_queue::{JobQueue, job_queue_clear};
#[cfg(feature = "spidermonkey")]
use crate::scripting::script_module::EnsureModuleHooksInitialized;
#[cfg(feature = "spidermonkey")]
use crate::tasks::task_source::TaskSourceName;

/// The stack of every thread that runs scripts: 8 MiB, to be consistent with other browsers. Boa checks
/// the stack that is left before it parses a text, and with less than 2 MiB it maps a new piece each time,
/// so the 2 MiB that a thread has by default make each `eval` and each first call of a function slower.
#[cfg(feature = "spidermonkey")]
pub(crate) const SCRIPT_STACK_SIZE: usize = 8 * 1024 * 1024;

/// The same on Boa: 64 MiB of address space, of which only what is used takes memory. Boa stops a script by
/// the number of nested calls (`limits::RECURSION_LIMIT` in `preck-js`), not by the stack that is left, so the
/// stack has to hold the deepest recursion through native code that the number allows and, below that, the
/// browser's own work that the script asks for, as layout. Event listeners inside each other took about 28 MiB in
/// a release build before `limits::NATIVE_DEPTH_LIMIT` ended them earlier; getters still go as deep as the number
/// allows. `tests/boa/stack` fails with too little.
#[cfg(not(feature = "spidermonkey"))]
pub(crate) const SCRIPT_STACK_SIZE: usize = 64 * 1024 * 1024;

#[cfg(feature = "spidermonkey")]
static SECURITY_CALLBACKS: JSSecurityCallbacks = JSSecurityCallbacks {
    contentSecurityPolicyAllows: Some(content_security_policy_allows),
    codeForEvalGets: Some(code_for_eval_gets),
    subsumes: Some(principals::subsumes),
};

#[derive(Clone, Copy, Debug, Eq, Hash, JSTraceable, MallocSizeOf, PartialEq)]
pub(crate) enum ScriptThreadEventCategory {
    SpawnPipeline,
    ConstellationMsg,
    DatabaseAccessEvent,
    DevtoolsMsg,
    DocumentEvent,
    FileRead,
    FontLoading,
    FormPlannedNavigation,
    Functional,
    GeolocationEvent,
    ImageCacheMsg,
    InputEvent,
    NavigationAndTraversalEvent,
    NetworkEvent,
    PortMessage,
    Rendering,
    Resize,
    ScriptEvent,
    SetScrollState,
    SetViewport,
    StylesheetLoad,
    TimerEvent,
    UpdateReplacedElement,
    WebSocketEvent,
    WorkerEvent,
    WorkletEvent,
    ServiceWorkerEvent,
    EnterFullscreen,
    ExitFullscreen,
    PerformanceTimelineTask,
    #[cfg(feature = "webgpu")]
    WebGPUMsg,
}

impl From<ScriptThreadEventCategory> for ProfilerCategory {
    fn from(category: ScriptThreadEventCategory) -> Self {
        match category {
            ScriptThreadEventCategory::SpawnPipeline => ProfilerCategory::ScriptSpawnPipeline,
            ScriptThreadEventCategory::ConstellationMsg => ProfilerCategory::ScriptConstellationMsg,
            ScriptThreadEventCategory::DatabaseAccessEvent => {
                ProfilerCategory::ScriptDatabaseAccessEvent
            },
            ScriptThreadEventCategory::DevtoolsMsg => ProfilerCategory::ScriptDevtoolsMsg,
            ScriptThreadEventCategory::DocumentEvent => ProfilerCategory::ScriptDocumentEvent,
            ScriptThreadEventCategory::EnterFullscreen => ProfilerCategory::ScriptEnterFullscreen,
            ScriptThreadEventCategory::ExitFullscreen => ProfilerCategory::ScriptExitFullscreen,
            ScriptThreadEventCategory::FileRead => ProfilerCategory::ScriptFileRead,
            ScriptThreadEventCategory::FontLoading => ProfilerCategory::ScriptFontLoading,
            ScriptThreadEventCategory::Functional => ProfilerCategory::ScriptFunctional,
            ScriptThreadEventCategory::FormPlannedNavigation => {
                ProfilerCategory::ScriptPlannedNavigation
            },
            ScriptThreadEventCategory::GeolocationEvent => ProfilerCategory::ScriptGeolocationEvent,
            ScriptThreadEventCategory::NavigationAndTraversalEvent => {
                ProfilerCategory::ScriptNavigationAndTraversalEvent
            },
            ScriptThreadEventCategory::ImageCacheMsg => ProfilerCategory::ScriptImageCacheMsg,
            ScriptThreadEventCategory::InputEvent => ProfilerCategory::ScriptInputEvent,
            ScriptThreadEventCategory::NetworkEvent => ProfilerCategory::ScriptNetworkEvent,
            ScriptThreadEventCategory::PerformanceTimelineTask => {
                ProfilerCategory::ScriptPerformanceEvent
            },
            ScriptThreadEventCategory::PortMessage => ProfilerCategory::ScriptPortMessage,
            ScriptThreadEventCategory::Resize => ProfilerCategory::ScriptResize,
            ScriptThreadEventCategory::Rendering => ProfilerCategory::ScriptRendering,
            ScriptThreadEventCategory::ScriptEvent => ProfilerCategory::ScriptEvent,
            ScriptThreadEventCategory::ServiceWorkerEvent => {
                ProfilerCategory::ScriptServiceWorkerEvent
            },
            ScriptThreadEventCategory::SetScrollState => ProfilerCategory::ScriptSetScrollState,
            ScriptThreadEventCategory::SetViewport => ProfilerCategory::ScriptSetViewport,
            ScriptThreadEventCategory::StylesheetLoad => ProfilerCategory::ScriptStylesheetLoad,
            ScriptThreadEventCategory::TimerEvent => ProfilerCategory::ScriptTimerEvent,
            ScriptThreadEventCategory::UpdateReplacedElement => {
                ProfilerCategory::ScriptUpdateReplacedElement
            },
            ScriptThreadEventCategory::WebSocketEvent => ProfilerCategory::ScriptWebSocketEvent,
            ScriptThreadEventCategory::WorkerEvent => ProfilerCategory::ScriptWorkerEvent,
            ScriptThreadEventCategory::WorkletEvent => ProfilerCategory::ScriptWorkletEvent,
            #[cfg(feature = "webgpu")]
            ScriptThreadEventCategory::WebGPUMsg => ProfilerCategory::ScriptWebGPUMsg,
        }
    }
}

impl From<ScriptThreadEventCategory> for ScriptHangAnnotation {
    fn from(category: ScriptThreadEventCategory) -> Self {
        match category {
            ScriptThreadEventCategory::SpawnPipeline => ScriptHangAnnotation::SpawnPipeline,
            ScriptThreadEventCategory::ConstellationMsg => ScriptHangAnnotation::ConstellationMsg,
            ScriptThreadEventCategory::DatabaseAccessEvent => {
                ScriptHangAnnotation::DatabaseAccessEvent
            },
            ScriptThreadEventCategory::DevtoolsMsg => ScriptHangAnnotation::DevtoolsMsg,
            ScriptThreadEventCategory::DocumentEvent => ScriptHangAnnotation::DocumentEvent,
            ScriptThreadEventCategory::InputEvent => ScriptHangAnnotation::InputEvent,
            ScriptThreadEventCategory::FileRead => ScriptHangAnnotation::FileRead,
            ScriptThreadEventCategory::FontLoading => ScriptHangAnnotation::FontLoading,
            ScriptThreadEventCategory::Functional => ScriptHangAnnotation::Functional,
            ScriptThreadEventCategory::FormPlannedNavigation => {
                ScriptHangAnnotation::FormPlannedNavigation
            },
            ScriptThreadEventCategory::GeolocationEvent => ScriptHangAnnotation::GeolocationEvent,
            ScriptThreadEventCategory::NavigationAndTraversalEvent => {
                ScriptHangAnnotation::NavigationAndTraversalEvent
            },
            ScriptThreadEventCategory::ImageCacheMsg => ScriptHangAnnotation::ImageCacheMsg,
            ScriptThreadEventCategory::NetworkEvent => ScriptHangAnnotation::NetworkEvent,
            ScriptThreadEventCategory::Rendering => ScriptHangAnnotation::Rendering,
            ScriptThreadEventCategory::Resize => ScriptHangAnnotation::Resize,
            ScriptThreadEventCategory::ScriptEvent => ScriptHangAnnotation::ScriptEvent,
            ScriptThreadEventCategory::SetScrollState => ScriptHangAnnotation::SetScrollState,
            ScriptThreadEventCategory::SetViewport => ScriptHangAnnotation::SetViewport,
            ScriptThreadEventCategory::StylesheetLoad => ScriptHangAnnotation::StylesheetLoad,
            ScriptThreadEventCategory::TimerEvent => ScriptHangAnnotation::TimerEvent,
            ScriptThreadEventCategory::UpdateReplacedElement => {
                ScriptHangAnnotation::UpdateReplacedElement
            },
            ScriptThreadEventCategory::WebSocketEvent => ScriptHangAnnotation::WebSocketEvent,
            ScriptThreadEventCategory::WorkerEvent => ScriptHangAnnotation::WorkerEvent,
            ScriptThreadEventCategory::WorkletEvent => ScriptHangAnnotation::WorkletEvent,
            ScriptThreadEventCategory::ServiceWorkerEvent => {
                ScriptHangAnnotation::ServiceWorkerEvent
            },
            ScriptThreadEventCategory::EnterFullscreen => ScriptHangAnnotation::EnterFullscreen,
            ScriptThreadEventCategory::ExitFullscreen => ScriptHangAnnotation::ExitFullscreen,
            ScriptThreadEventCategory::PerformanceTimelineTask => {
                ScriptHangAnnotation::PerformanceTimelineTask
            },
            ScriptThreadEventCategory::PortMessage => ScriptHangAnnotation::PortMessage,
            #[cfg(feature = "webgpu")]
            ScriptThreadEventCategory::WebGPUMsg => ScriptHangAnnotation::WebGPUMsg,
        }
    }
}

#[cfg(feature = "spidermonkey")]
#[expect(unsafe_code)]
/// <https://html.spec.whatwg.org/multipage/#the-hostpromiserejectiontracker-implementation>
unsafe extern "C" fn promise_rejection_tracker(
    cx: *mut RawJSContext,
    muted_errors: bool,
    promise: HandleObject,
    state: PromiseRejectionHandlingState,
    _data: *mut c_void,
) {
    // Step 1. Let script be the running script.
    // Step 2. If script is a classic script and script's muted errors is true, then return.
    if muted_errors {
        return;
    }

    // Step 3.
    // SAFETY: it is safe to construct a JSContext from engine hook.
    let mut cx = unsafe { JSContext::from_ptr(NonNull::new(cx).unwrap()) };
    let mut realm = CurrentRealm::assert(&mut cx);

    let global = GlobalScope::from_current_realm(&mut realm);
    let cx = &mut realm;

    wrap_panic(&mut || {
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
                    return;
                }

                // Step 5-2.
                if !global
                    .get_consumed_rejections()
                    .borrow()
                    .contains(&Heap::boxed(promise.get()))
                {
                    return;
                }

                // Step 5-3.
                global.remove_consumed_rejection(promise);

                let target = Trusted::new(global.upcast::<EventTarget>());
                let promise =
                    Promise::new_with_js_promise(cx, unsafe { Handle::from_raw(promise) });
                let trusted_promise = TrustedPromise::from(&promise);

                // Step 5-4.
                global.task_manager().dom_manipulation_task_source().queue(
                task!(rejection_handled_event: move |cx| {
                    let target = target.root();
                    let root_promise = trusted_promise.root(cx);

                    rooted!(&in(cx) let mut reason = UndefinedValue());
                    unsafe {
                        JS_GetPromiseResult(root_promise.reflector().get_jsobject(), reason.handle_mut());
                    }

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
                })
                );
            },
        };
    })
}

#[cfg(feature = "spidermonkey")]
#[expect(unsafe_code)]
fn safely_convert_null_to_string(cx: &JSContext, str_: HandleString) -> DOMString {
    unsafe {
        // Non null string is a valid string.
        DOMString::from_raw_js_string(cx, *str_)
    }
    .unwrap_or_default()
}

#[cfg(feature = "spidermonkey")]
#[expect(unsafe_code)]
unsafe extern "C" fn code_for_eval_gets(
    cx: *mut RawJSContext,
    code: HandleObject,
    code_for_eval: MutableHandleString,
) -> bool {
    // SAFETY: We are in SM hook
    let (mut cx, code) = unsafe {
        (
            JSContext::from_ptr(NonNull::new(cx).unwrap()),
            RustHandleObject::from_raw(code),
        )
    };
    let cx = &mut cx;
    if let Ok(trusted_script) = root_from_handleobject::<TrustedScript>(cx, code) {
        let script_str = trusted_script.data().str();
        let s = js::conversions::Utf8Chars::from(&*script_str);
        let new_string = unsafe { JS_NewStringCopyUTF8N(cx, &*s as *const _) };
        code_for_eval.set(new_string);
    }
    true
}

#[cfg(feature = "spidermonkey")]
#[expect(unsafe_code)]
unsafe extern "C" fn content_security_policy_allows(
    cx: *mut RawJSContext,
    runtime_code: RuntimeCode,
    code_string: HandleString,
    compilation_type: CompilationType,
    parameter_strings: RawHandle<StackGCVector<*mut JSString>>,
    body_string: HandleString,
    parameter_args: RawHandle<StackGCVector<JSVal>>,
    body_arg: RawHandleValue,
    can_compile_strings: *mut bool,
) -> bool {
    let mut allowed = false;
    // SAFETY: We are in SM hook
    let mut cx = unsafe { JSContext::from_ptr(NonNull::new(cx).unwrap()) };
    let cx = &mut cx;
    wrap_panic(&mut || {
        // SpiderMonkey provides null pointer when executing webassembly.
        let mut realm = CurrentRealm::assert(cx);
        let global = GlobalScope::from_current_realm(&mut realm);
        // If we don't have any CSP checks to run, short-circuit all logic here
        allowed = global.call_on_csp_list(|csp_list| csp_list.is_none()) ||
            match runtime_code {
                RuntimeCode::JS => {
                    let parameter_strings = unsafe { Handle::from_raw(parameter_strings) };
                    let parameter_strings_length = parameter_strings.len();
                    let mut parameter_strings_vec =
                        Vec::with_capacity(parameter_strings_length as usize);

                    for i in 0..parameter_strings_length {
                        let Some(str_) = parameter_strings.at(i) else {
                            unreachable!();
                        };
                        parameter_strings_vec.push(safely_convert_null_to_string(cx, str_.into()));
                    }

                    let parameter_args = unsafe { Handle::from_raw(parameter_args) };
                    let parameter_args_length = parameter_args.len();
                    let mut parameter_args_vec = Vec::with_capacity(parameter_args_length as usize);

                    for i in 0..parameter_args_length {
                        let Some(arg) = parameter_args.at(i) else {
                            unreachable!();
                        };
                        let value = arg.into_handle().get();
                        if value.is_object() {
                            if let Ok(trusted_script) =
                                unsafe { root_from_object::<TrustedScript>(cx, value.to_object()) }
                            {
                                parameter_args_vec
                                    .push(TrustedScriptOrString::TrustedScript(trusted_script));
                            } else {
                                // It's not a trusted script but a different object. Treat it
                                // as if it is a string, since we don't need the actual contents
                                // of the object.
                                parameter_args_vec
                                    .push(TrustedScriptOrString::String(DOMString::new()));
                            }
                        } else if value.is_string() {
                            // We don't need to know the specific string, only that it is untrusted
                            parameter_args_vec
                                .push(TrustedScriptOrString::String(DOMString::new()));
                        } else {
                            unreachable!();
                        }
                    }

                    let code_string = safely_convert_null_to_string(cx, code_string);
                    let body_string = safely_convert_null_to_string(cx, body_string);

                    TrustedScript::can_compile_string_with_trusted_type(
                        cx,
                        &global,
                        code_string,
                        compilation_type,
                        parameter_strings_vec,
                        body_string,
                        parameter_args_vec,
                        unsafe { HandleValue::from_raw(body_arg) },
                    )
                },
                RuntimeCode::WASM => global
                    .call_on_csp_list(|csp_list| csp_list.is_wasm_evaluation_allowed(cx, &global)),
            };
    });
    unsafe { *can_compile_strings = allowed };
    true
}

#[expect(unsafe_code)]
/// <https://html.spec.whatwg.org/multipage/#notify-about-rejected-promises>
pub(crate) fn notify_about_rejected_promises(cx: &mut JSContext, global: &GlobalScope) {
    // Step 1. Let list be a clone of global's about-to-be-notified rejected promises list.
    let uncaught_rejections: Vec<TrustedPromise> = {
        global
            .get_uncaught_rejections()
            .borrow()
            .iter()
            .map(|promise| {
                let promise =
                    Promise::new_with_js_promise(cx, unsafe { Handle::from_raw(promise.handle()) });

                TrustedPromise::from(&promise)
            })
            .collect()
    };
    global.get_uncaught_rejections().safe_borrow_mut(cx).clear();

    // Step 2. If list is empty, then return.
    if uncaught_rejections.is_empty() {
        return;
    }

    // Step 3. Empty global's about-to-be-notified rejected promises list.
    // NOTE: We did this as part of Step 1. using the "drain(..)" call.

    // Step 4. Queue a global task on the DOM manipulation task source given global to run the following step:
    let target = Trusted::new(global.upcast::<EventTarget>());
    global.task_manager().dom_manipulation_task_source().queue(
        task!(unhandled_rejection_event: move |cx| {
            let target = target.root();

            // Step 4.1 For each promise p of list:
            for promise in uncaught_rejections {
                let promise = promise.root(cx);

                // 4.1.1 If p.[[PromiseIsHandled]] is true, then continue.
                if promise.get_promise_is_handled() {
                    continue;
                }

                // Step 4.1.2 Let notCanceled be the result of firing an event named unhandledrejection at global,
                // using PromiseRejectionEvent, with the cancelable attribute initialized to true,
                // the promise attribute initialized to p, and the reason attribute initialized to p.[[PromiseResult]].
                rooted!(&in(cx) let mut reason = UndefinedValue());
                unsafe {
                    JS_GetPromiseResult(promise.reflector().get_jsobject(), reason.handle_mut());
                }

                let event = PromiseRejectionEvent::new(
                    cx,
                    &target.global(),
                    atom!("unhandledrejection"),
                    EventBubbles::DoesNotBubble,
                    EventCancelable::Cancelable,
                    &promise,
                    reason.handle(),
                );
                let not_canceled = event.upcast::<Event>().fire(cx, &target);

                // Step 4.1.3 If notCanceled is true, then the user agent may report
                // p.[[PromiseResult]] to a developer console.
                if not_canceled {
                    let global = target.global();
                    let reason_string = run_a_script::<DomTypeHolder, _, _>(
                        cx,
                        &global,
                        |cx: &mut JSContext| stringify_handle_value(cx, reason.handle()),
                    );
                    Console::internal_error(
                        cx,
                        &global,
                        format!("Unhandled promise rejection: {reason_string}")
                    );
                }

                // Step 4.1.4 If p.[[PromiseIsHandled]] is false, then append p to global's outstanding
                // rejected promises weak set.
                if !promise.get_promise_is_handled() {
                    target.global().add_consumed_rejection(promise.reflector().get_jsobject().into_handle());
                }
            }
        })
    );
}

#[cfg(feature = "spidermonkey")]
/// Data that is sent to SpiderMonkey runtime callbacks as a pointer, which allows access
/// to the `Runtime` state.
#[derive(Default, JSTraceable, MallocSizeOf)]
struct RuntimeCallbackData {
    script_event_loop_sender: Option<ScriptEventLoopSender>,
    #[no_trace]
    #[ignore_malloc_size_of = "ScriptThread measures its own memory itself."]
    script_thread: Option<Weak<ScriptThread>>,
}

/// What a runtime shares with the runtimes of its workers, and theirs. A runtime that a worker
/// was started from cannot be destroyed while that worker's runtime is there (mozjs asserts it),
/// so when a worker's is left, all above it are left too (issue #1883).
#[cfg(feature = "spidermonkey")]
#[derive(Default)]
struct Lineage {
    /// The runtime that this worker's was started from.
    parent: Option<Arc<Lineage>>,
    /// Set by a worker below this runtime whose own was left.
    left_child: AtomicBool,
}

#[cfg(feature = "spidermonkey")]
impl Lineage {
    fn ancestors(&self) -> impl Iterator<Item = &Lineage> {
        std::iter::successors(self.parent.as_deref(), |lineage| lineage.parent.as_deref())
    }
}

/// What a worker's runtime is made from.
#[cfg(feature = "spidermonkey")]
pub(crate) struct ParentOfWorker {
    runtime: ParentRuntime,
    lineage: Arc<Lineage>,
}

/// What the `JSContext` holds pointers to: the job queue, and the data of the callbacks, one of
/// which helper threads call to hand a task to the event loop. Freed only after the context is
/// destroyed, and left with it otherwise.
#[cfg(feature = "spidermonkey")]
#[derive(JSTraceable, MallocSizeOf)]
struct HeldByContext {
    job_queue: JobQueue,
    /// The data that is set on the SpiderMonkey runtime callbacks as a pointer.
    callback_data: Box<RuntimeCallbackData>,
    /// Set when the context is left, so that a debug build stops if this is freed all the same.
    left: bool,
}

#[cfg(feature = "spidermonkey")]
impl Drop for HeldByContext {
    fn drop(&mut self) {
        debug_assert!(!self.left, "freed under a context that was left");
    }
}

#[cfg(feature = "spidermonkey")]
#[derive(JSTraceable, MallocSizeOf)]
pub(crate) struct Runtime {
    /// `None` only while the `Runtime` is dropped.
    #[ignore_malloc_size_of = "Type from mozjs"]
    rt: Option<RustRuntime>,
    /// Where this runtime stands among those of a page and its workers.
    #[no_trace]
    #[ignore_malloc_size_of = "A few bytes"]
    lineage: Arc<Lineage>,
    /// `None` only while the `Runtime` is dropped.
    held: Option<HeldByContext>,
    /// The last field: the count goes down when everything above is gone or left.
    #[no_trace]
    #[ignore_malloc_size_of = "Holds nothing"]
    _counted: CountedRuntime,
}

#[cfg(feature = "spidermonkey")]
impl Runtime {
    /// Create a new runtime, optionally with the given [`SendableTaskSource`] for networking.
    ///
    /// # Safety
    ///
    /// If panicking does not abort the program, any threads with child runtimes will continue
    /// executing after the thread with the parent runtime panics, but they will be in an
    /// invalid and undefined state.
    ///
    /// This, like many calls to SpiderMoney API, is unsafe.
    #[expect(unsafe_code)]
    pub(crate) fn new(main_thread_sender: Option<ScriptEventLoopSender>) -> Runtime {
        unsafe { Self::new_with_parent(None, main_thread_sender) }
    }

    #[allow(unsafe_code)]
    /// ## Safety
    /// - only one `JSContext` can exist on the thread at a time (see note in [JSContext::from_ptr])
    /// - the `JSContext` must not outlive the `Runtime`
    pub(crate) unsafe fn cx(&self) -> JSContext {
        unsafe { JSContext::from_ptr(RustRuntime::get().unwrap()) }
    }

    /// What the runtime of a worker that this one's script starts is made from.
    pub(crate) fn prepare_for_new_child(&self) -> ParentOfWorker {
        ParentOfWorker {
            runtime: self.deref().prepare_for_new_child(),
            lineage: self.lineage.clone(),
        }
    }

    /// Create a new runtime, optionally with the given [`ParentOfWorker`] and [`SendableTaskSource`]
    /// for networking.
    ///
    /// # Safety
    ///
    /// If panicking does not abort the program, any threads with child runtimes will continue
    /// executing after the thread with the parent runtime panics, but they will be in an
    /// invalid and undefined state.
    ///
    /// The `parent` pointer in the [`ParentOfWorker`] argument must point to a valid object in memory.
    ///
    /// This, like many calls to the SpiderMoney API, is unsafe.
    #[expect(unsafe_code)]
    pub(crate) unsafe fn new_with_parent(
        parent: Option<ParentOfWorker>,
        script_event_loop_sender: Option<ScriptEventLoopSender>,
    ) -> Runtime {
        // First: the engine is not shut down while this thread makes its runtime.
        let counted = CountedRuntime::count();
        let mut lineage = Lineage::default();
        let mut runtime = if let Some(parent) = parent {
            lineage.parent = Some(parent.lineage);
            unsafe { RustRuntime::create_with_parent(parent.runtime) }
        } else {
            RustRuntime::new(counted.engine_handle())
        };
        let cx = runtime.cx();

        let have_event_loop_sender = script_event_loop_sender.is_some();
        let runtime_callback_data = Box::new(RuntimeCallbackData {
            script_event_loop_sender,
            script_thread: None,
        });
        let runtime_callback_data = Box::into_raw(runtime_callback_data);

        unsafe {
            JS_AddExtraGCRootsTracer(
                cx,
                Some(trace_rust_roots),
                runtime_callback_data as *mut c_void,
            );

            JS_SetSecurityCallbacks(cx, &SECURITY_CALLBACKS);

            JS_InitDestroyPrincipalsCallback(cx, Some(principals::destroy_servo_jsprincipal));
            JS_InitReadPrincipalsCallback(cx, Some(principals::read_jsprincipal));

            // Needed for debug assertions about whether GC is running.
            if cfg!(debug_assertions) {
                JS_SetGCCallback(cx, Some(debug_gc_callback), ptr::null_mut());
            }

            if opts::get()
                .debug
                .is_enabled(DiagnosticsLoggingOption::GcProfile)
            {
                SetGCSliceCallback(cx, Some(gc_slice_callback));
            }
        }

        unsafe extern "C" fn empty_wrapper_callback(_: *mut RawJSContext, _: HandleObject) -> bool {
            true
        }
        unsafe extern "C" fn empty_has_released_callback(_: HandleObject) -> bool {
            // fixme: return true when the Drop impl for a DOM object has been invoked
            false
        }

        unsafe {
            SetDOMCallbacks(cx, &DOM_CALLBACKS);
            SetPreserveWrapperCallbacks(
                cx,
                Some(empty_wrapper_callback),
                Some(empty_has_released_callback),
            );
        }

        unsafe extern "C" fn dispatch_to_event_loop(
            data: *mut c_void,
            dispatchable: *mut DispatchablePointer,
        ) -> bool {
            let runtime_callback_data: &RuntimeCallbackData =
                unsafe { &*(data as *mut RuntimeCallbackData) };
            let Some(script_event_loop_sender) =
                runtime_callback_data.script_event_loop_sender.as_ref()
            else {
                return false;
            };

            let runnable = Runnable(dispatchable);
            let task = task!(dispatch_to_event_loop_message: move |cx| {
                runnable.run(cx, Dispatchable_MaybeShuttingDown::NotShuttingDown);
            });

            script_event_loop_sender
                .send(CommonScriptMsg::Task(
                    ScriptThreadEventCategory::NetworkEvent,
                    Box::new(task),
                    None, /* pipeline_id */
                    TaskSourceName::Networking,
                ))
                .is_ok()
        }

        if have_event_loop_sender {
            unsafe {
                SetUpEventLoopDispatch(
                    cx,
                    Some(dispatch_to_event_loop),
                    None,
                    None,
                    runtime_callback_data as *mut c_void,
                );
            }
        }

        unsafe {
            InitConsumeStreamCallback(cx, Some(consume_stream), Some(report_stream_error));
        }

        let cx_opts;
        let job_queue;
        unsafe {
            let cx = runtime.cx();
            job_queue = JobQueue::new();
            job_queue.set_on_context(cx);
            SetPromiseRejectionTrackerCallback(
                cx,
                Some(promise_rejection_tracker),
                ptr::null_mut(),
            );

            RegisterScriptEnvironmentPreparer(
                cx.raw_cx(),
                Some(invoke_script_environment_preparer),
            );

            EnsureModuleHooksInitialized(runtime.rt());

            let cx = runtime.cx();

            set_gc_zeal_options(cx.raw_cx());

            // Enable or disable the JITs.
            cx_opts = &mut *ContextOptionsRef(cx);
            JS_SetGlobalJitCompilerOption(
                cx,
                JSJitCompilerOption::JSJITCOMPILER_BASELINE_INTERPRETER_ENABLE,
                pref!(js_baseline_interpreter_enabled) as u32,
            );
            JS_SetGlobalJitCompilerOption(
                cx,
                JSJitCompilerOption::JSJITCOMPILER_BASELINE_ENABLE,
                pref!(js_baseline_jit_enabled) as u32,
            );
            JS_SetGlobalJitCompilerOption(
                cx,
                JSJitCompilerOption::JSJITCOMPILER_ION_ENABLE,
                pref!(js_ion_enabled) as u32,
            );
        }
        cx_opts.compileOptions_.asmJSOption_ = if pref!(js_asmjs_enabled) {
            AsmJSOption::Enabled
        } else {
            AsmJSOption::DisabledByAsmJSPref
        };
        let wasm_enabled = pref!(js_wasm_enabled);
        cx_opts.set_wasm_(wasm_enabled);
        if wasm_enabled {
            // If WASM is enabled without setting the buildIdOp,
            // initializing a module will report an out of memory error.
            // https://dxr.mozilla.org/mozilla-central/source/js/src/wasm/WasmTypes.cpp#458
            unsafe { SetProcessBuildIdOp(Some(servo_build_id)) };
        }
        cx_opts.set_wasmBaseline_(pref!(js_wasm_baseline_enabled));
        cx_opts.set_wasmIon_(pref!(js_wasm_ion_enabled));
        // Only capture async stacks for debuggee realms.
        // Otherwise, SM records `SavedFrame` for every promise, which only devtools can observe.
        // See benchmark in <https://github.com/servo/servo/pull/50141>
        cx_opts.set_asyncStackCaptureDebuggeeOnly_(true);

        unsafe {
            let cx = runtime.cx();
            // TODO: handle js.throw_on_asmjs_validation_failure (needs new Spidermonkey)
            JS_SetGlobalJitCompilerOption(
                cx,
                JSJitCompilerOption::JSJITCOMPILER_NATIVE_REGEXP_ENABLE,
                pref!(js_native_regex_enabled) as u32,
            );
            JS_SetOffthreadIonCompilationEnabled(cx, pref!(js_offthread_compilation_enabled));
            JS_SetGlobalJitCompilerOption(
                cx,
                JSJitCompilerOption::JSJITCOMPILER_BASELINE_WARMUP_TRIGGER,
                if pref!(js_baseline_jit_unsafe_eager_compilation_enabled) {
                    0
                } else {
                    u32::MAX
                },
            );
            JS_SetGlobalJitCompilerOption(
                cx,
                JSJitCompilerOption::JSJITCOMPILER_ION_NORMAL_WARMUP_TRIGGER,
                if pref!(js_ion_unsafe_eager_compilation_enabled) {
                    0
                } else {
                    u32::MAX
                },
            );
            // TODO: handle js.discard_system_source.enabled
            // TODO: handle js.asyncstack.enabled (needs new Spidermonkey)
            // TODO: handle js.throw_on_debugee_would_run (needs new Spidermonkey)
            // TODO: handle js.dump_stack_on_debugee_would_run (needs new Spidermonkey)
            // TODO: handle js.shared_memory.enabled
            JS_SetGCParameter(
                cx,
                JSGCParamKey::JSGC_MAX_BYTES,
                in_range(pref!(js_mem_max), 1, 0x100)
                    .map(|val| (val * 1024 * 1024) as u32)
                    .unwrap_or(u32::MAX),
            );

            // Pre-barriers aren't implemented correctly at the moment, so this preference
            // defaults to false.
            JS_SetGCParameter(
                cx,
                JSGCParamKey::JSGC_INCREMENTAL_GC_ENABLED,
                pref!(js_mem_gc_incremental_enabled) as u32,
            );

            JS_SetGCParameter(
                cx,
                JSGCParamKey::JSGC_PER_ZONE_GC_ENABLED,
                pref!(js_mem_gc_per_zone_enabled) as u32,
            );
            if let Some(val) = in_range(pref!(js_mem_gc_incremental_slice_ms), 0, 100_000) {
                JS_SetGCParameter(cx, JSGCParamKey::JSGC_SLICE_TIME_BUDGET_MS, val as u32);
            }
            JS_SetGCParameter(
                cx,
                JSGCParamKey::JSGC_COMPACTING_ENABLED,
                pref!(js_mem_gc_compacting_enabled) as u32,
            );

            if let Some(val) = in_range(pref!(js_mem_gc_high_frequency_time_limit_ms), 0, 10_000) {
                JS_SetGCParameter(cx, JSGCParamKey::JSGC_HIGH_FREQUENCY_TIME_LIMIT, val as u32);
            }
            if let Some(val) = in_range(pref!(js_mem_gc_low_frequency_heap_growth), 0, 10_000) {
                JS_SetGCParameter(cx, JSGCParamKey::JSGC_LOW_FREQUENCY_HEAP_GROWTH, val as u32);
            }
            if let Some(val) = in_range(pref!(js_mem_gc_high_frequency_heap_growth_min), 0, 10_000)
            {
                JS_SetGCParameter(
                    cx,
                    JSGCParamKey::JSGC_HIGH_FREQUENCY_LARGE_HEAP_GROWTH,
                    val as u32,
                );
            }
            if let Some(val) = in_range(pref!(js_mem_gc_high_frequency_heap_growth_max), 0, 10_000)
            {
                JS_SetGCParameter(
                    cx,
                    JSGCParamKey::JSGC_HIGH_FREQUENCY_SMALL_HEAP_GROWTH,
                    val as u32,
                );
            }
            if let Some(val) = in_range(pref!(js_mem_gc_high_frequency_low_limit_mb), 0, 10_000) {
                JS_SetGCParameter(cx, JSGCParamKey::JSGC_SMALL_HEAP_SIZE_MAX, val as u32);
            }
            if let Some(val) = in_range(pref!(js_mem_gc_high_frequency_high_limit_mb), 0, 10_000) {
                JS_SetGCParameter(cx, JSGCParamKey::JSGC_LARGE_HEAP_SIZE_MIN, val as u32);
            }
            if let Some(val) = in_range(pref!(js_mem_gc_empty_chunk_count_min), 0, 10_000) {
                JS_SetGCParameter(cx, JSGCParamKey::JSGC_MIN_EMPTY_CHUNK_COUNT, val as u32);
            }
            if let Some(val) = in_range(pref!(js_mem_gc_malloc_threshold_base_mb), 0, 10_000) {
                JS_SetGCParameter(cx, JSGCParamKey::JSGC_MALLOC_THRESHOLD_BASE, val as u32);
            }
            if let Some(val) = in_range(pref!(js_mem_gc_urgent_threshold_mb), 0, 10_000) {
                JS_SetGCParameter(cx, JSGCParamKey::JSGC_URGENT_THRESHOLD_MB, val as u32);
            }
        }
        Runtime {
            rt: Some(runtime),
            lineage: Arc::new(lineage),
            held: Some(HeldByContext {
                job_queue,
                callback_data: unsafe { Box::from_raw(runtime_callback_data) },
                left: false,
            }),
            _counted: counted,
        }
    }

    pub(crate) fn set_script_thread(&mut self, script_thread: Weak<ScriptThread>) {
        self.held
            .as_mut()
            .expect("there until the runtime is dropped")
            .callback_data
            .script_thread
            .replace(script_thread);
    }

    pub(crate) fn thread_safe_js_context(&self) -> ThreadSafeJSContext {
        self.deref().thread_safe_js_context()
    }
}

#[cfg(feature = "spidermonkey")]
impl Drop for Runtime {
    fn drop(&mut self) {
        // Clear our main microtask_queue.
        job_queue_clear(self.deref().cx_no_gc());

        LivePromiseReferences::destruct();
        script_bindings::refcounted::LiveDOMReferences::destruct();
        mark_runtime_dead();

        // A thread that ends by a panic may have left an object half made or half changed.
        // Destroying the `JSContext` would finalize every object, that one too, and end the
        // process (issue #1816). So the context, all that is in it and all that it points to
        // are left as they are, a limited number of times in a process.
        // A runtime above a left one is left too, panic or not (see `Lineage`). So a worker's
        // is left only if there is room for all above it.
        let leave = self.lineage.left_child.load(Ordering::SeqCst) ||
            (thread::panicking() && {
                let above = self
                    .lineage
                    .ancestors()
                    .filter(|lineage| !lineage.left_child.load(Ordering::SeqCst))
                    .count();
                leave_runtime(1 + above as u64, pref!(js_panicked_runtimes_left_max))
            });
        if leave {
            for lineage in self.lineage.ancestors() {
                lineage.left_child.store(true, Ordering::SeqCst);
            }
            std::mem::forget(self.rt.take());
            if let Some(mut held) = self.held.take() {
                held.left = true;
                std::mem::forget(held);
            }
        } else {
            // Before the fields that it points to.
            drop(self.rt.take());
        }
    }
}

#[cfg(feature = "spidermonkey")]
impl Deref for Runtime {
    type Target = RustRuntime;
    fn deref(&self) -> &RustRuntime {
        self.rt
            .as_ref()
            .expect("the runtime is there until it is dropped")
    }
}

#[cfg(feature = "spidermonkey")]
impl DerefMut for Runtime {
    fn deref_mut(&mut self) -> &mut RustRuntime {
        self.rt
            .as_mut()
            .expect("the runtime is there until it is dropped")
    }
}

#[cfg(feature = "spidermonkey")]
fn in_range<T: PartialOrd + Copy>(val: T, min: T, max: T) -> Option<T> {
    if val < min || val >= max {
        None
    } else {
        Some(val)
    }
}

#[cfg(feature = "spidermonkey")]
thread_local!(static MALLOC_SIZE_OF_OPS: Cell<*mut MallocSizeOfOps> = const { Cell::new(ptr::null_mut()) });

#[cfg(feature = "spidermonkey")]
#[derive(Default)]
struct InterfaceSizeData {
    /// How many live instances of this interface exist.
    count: usize,
    /// The total number of bytes allocated for instances of this interface.
    bytes: usize,
}

#[cfg(feature = "spidermonkey")]
struct GlobalSizeData {
    /// The URL associated with this global.
    url: ServoUrl,
    /// A map of WebIDL interface names to size information.
    interface_sizes: HashMap<&'static str, InterfaceSizeData>,
    /// Is this global considered dead?
    is_zombie: bool,
}

#[cfg(feature = "spidermonkey")]
#[derive(Default)]
/// A map of globals to size information for those globals.
/// The key is the global's JS reflector pointer as an integer.
pub(crate) struct PerGlobalInterfaceSizes(HashMap<usize, GlobalSizeData>);

#[cfg(feature = "spidermonkey")]
thread_local!(
    static DOM_OBJECT_SIZES: LazyCell<DomRefCell<PerGlobalInterfaceSizes>> = const {
        LazyCell::new(Default::default)
    }
);

#[cfg(feature = "spidermonkey")]
#[expect(unsafe_code)]
unsafe extern "C" fn get_size(obj: *mut JSObject) -> usize {
    let ops = MALLOC_SIZE_OF_OPS.get();
    ALREADY_COMPUTED_OBJECTS.with(|objects| {
        let ignored = objects.borrow();
        DOM_OBJECT_SIZES.with(|dom_sizes| {
            let mut per_global_interface_sizes = dom_sizes.borrow_mut();
            compute_size(
                obj,
                unsafe { &mut *ops },
                &ignored,
                Some(&mut per_global_interface_sizes),
            )
        })
    })
}

#[cfg(feature = "spidermonkey")]
thread_local!(static GC_CYCLE_START: Cell<Option<Instant>> = const { Cell::new(None) });
#[cfg(feature = "spidermonkey")]
thread_local!(static GC_SLICE_START: Cell<Option<Instant>> = const { Cell::new(None) });

#[cfg(feature = "spidermonkey")]
#[expect(unsafe_code)]
unsafe extern "C" fn gc_slice_callback(
    _cx: *mut RawJSContext,
    progress: GCProgress,
    desc: *const GCDescription,
) {
    match progress {
        GCProgress::GC_CYCLE_BEGIN => GC_CYCLE_START.with(|start| {
            start.set(Some(Instant::now()));
            println!("GC cycle began");
        }),
        GCProgress::GC_SLICE_BEGIN => GC_SLICE_START.with(|start| {
            start.set(Some(Instant::now()));
            println!("GC slice began");
        }),
        GCProgress::GC_SLICE_END => GC_SLICE_START.with(|start| {
            let duration = start.get().unwrap().elapsed();
            start.set(None);
            println!("GC slice ended: duration={:?}", duration);
        }),
        GCProgress::GC_CYCLE_END => GC_CYCLE_START.with(|start| {
            let duration = start.get().unwrap().elapsed();
            start.set(None);
            println!("GC cycle ended: duration={:?}", duration);
        }),
    };
    if !desc.is_null() {
        let desc: &GCDescription = unsafe { &*desc };
        let options = match desc.options_ {
            GCOptions::Normal => "Normal",
            GCOptions::Shrink => "Shrink",
            GCOptions::Shutdown => "Shutdown",
        };
        println!("  isZone={}, options={}", desc.isZone_, options);
    }
    let _ = stdout().flush();
}

#[cfg(feature = "spidermonkey")]
#[expect(unsafe_code)]
unsafe extern "C" fn debug_gc_callback(
    _cx: *mut RawJSContext,
    status: JSGCStatus,
    _reason: GCReason,
    _data: *mut os::raw::c_void,
) {
    match status {
        JSGCStatus::JSGC_BEGIN => thread_state::enter(ThreadState::IN_GC),
        JSGCStatus::JSGC_END => thread_state::exit(ThreadState::IN_GC),
    }
}

#[cfg(feature = "spidermonkey")]
#[expect(unsafe_code)]
unsafe extern "C" fn trace_rust_roots(tr: *mut JSTracer, data: *mut os::raw::c_void) {
    if !runtime_is_alive() {
        return;
    }
    trace!("starting custom root handler");

    let runtime_callback_data = unsafe { &*(data as *const RuntimeCallbackData) };
    if let Some(script_thread) = runtime_callback_data
        .script_thread
        .as_ref()
        .and_then(Weak::upgrade)
    {
        trace!("tracing fields of ScriptThread");
        unsafe { script_thread.trace(tr) };
    };

    unsafe {
        trace_roots(tr);
        trace_refcounted_objects(tr);
        settings_stack::trace(tr);
    }
    trace!("done custom root handler");
}

#[cfg(feature = "spidermonkey")]
#[expect(unsafe_code)]
unsafe extern "C" fn servo_build_id(build_id: *mut BuildIdCharVector) -> bool {
    let servo_id = c"Servo";
    unsafe { SetBuildId(build_id, servo_id.as_ptr(), servo_id.count_bytes()) }
}

#[cfg(feature = "spidermonkey")]
#[expect(unsafe_code)]
#[cfg(feature = "debugmozjs")]
unsafe fn set_gc_zeal_options(cx: *mut RawJSContext) {
    use js::jsapi::SetGCZeal;

    let level = match pref!(js_mem_gc_zeal_level) {
        level @ 0..=14 => level as u8,
        _ => return,
    };
    let frequency = match pref!(js_mem_gc_zeal_frequency) {
        frequency if frequency >= 0 => frequency as u32,
        // https://searchfox.org/mozilla-esr128/source/js/public/GCAPI.h#1392
        _ => 5000,
    };
    unsafe {
        SetGCZeal(cx, level, frequency);
    }
}

#[cfg(feature = "spidermonkey")]
#[expect(unsafe_code)]
#[cfg(not(feature = "debugmozjs"))]
unsafe fn set_gc_zeal_options(_: *mut RawJSContext) {}

#[cfg(feature = "spidermonkey")]
thread_local!(static ALREADY_COMPUTED_OBJECTS: LazyCell<DomRefCell<HashSet<*const JSObject>>> = const {
    LazyCell::new(Default::default)
});

#[cfg(feature = "spidermonkey")]
#[expect(unsafe_code)]
pub(crate) fn compute_size(
    obj: *mut JSObject,
    ops: &mut MallocSizeOfOps,
    ignored: &HashSet<*const JSObject>,
    per_global_interface_sizes: Option<&mut PerGlobalInterfaceSizes>,
) -> usize {
    if ignored.contains(&(obj as *const JSObject)) {
        return 0;
    }

    match unsafe { get_dom_class(obj) } {
        Ok(v) => {
            let dom_object = unsafe { private_from_object(obj) as *const c_void };

            if dom_object.is_null() {
                return 0;
            }
            let size = unsafe { (v.malloc_size_of)(&mut *ops, dom_object) };

            let Some(per_global_interface_sizes) = per_global_interface_sizes else {
                return size;
            };

            let global = unsafe { js::jsapi::GetNonCCWObjectGlobal(obj) };
            let interface = v.interface_chain[v.depth as usize];
            let interface_size = per_global_interface_sizes
                .0
                .entry(global as usize)
                .or_insert_with(|| {
                    let global = unsafe { GlobalScope::from_object(obj) };
                    GlobalSizeData {
                        url: global.get_url(),
                        interface_sizes: HashMap::new(),
                        is_zombie: global
                            .downcast::<Window>()
                            .is_some_and(|window| !window.is_alive()),
                    }
                })
                .interface_sizes
                .entry(interface.into())
                .or_default();
            interface_size.count += 1;
            interface_size.bytes += size;
            // Always report a size of zero, since we report this value
            // in a separate tree from the main JS heap.
            0
        },
        Err(_e) => 0,
    }
}

#[cfg(feature = "spidermonkey")]
#[expect(unsafe_code)]
pub(crate) fn get_reports(
    cx: &mut JSContext,
    path_seg: String,
    ops: &mut MallocSizeOfOps,
    already_computed_objects: HashSet<*const JSObject>,
) -> Vec<Report> {
    MALLOC_SIZE_OF_OPS.with(|ops_tls| ops_tls.set(ops));
    ALREADY_COMPUTED_OBJECTS.with(|objects| {
        *objects.safe_borrow_mut(cx) = already_computed_objects;
    });

    let stats = unsafe {
        let mut stats = ::std::mem::zeroed();
        if !CollectServoSizes(cx, &mut stats, Some(get_size)) {
            return vec![];
        }
        stats
    };
    MALLOC_SIZE_OF_OPS.with(|ops| ops.set(ptr::null_mut()));
    ALREADY_COMPUTED_OBJECTS.with(|objects| {
        let mut objects = objects.safe_borrow_mut(cx);
        objects.clear();
        objects.shrink_to_fit();
    });

    let mut reports = vec![];
    let mut report = |mut path_suffix, kind, size| {
        let mut path = path![path_seg, "js"];
        path.append(&mut path_suffix);
        reports.push(Report { path, kind, size })
    };

    DOM_OBJECT_SIZES.with(|sizes| {
        let mut sizes = sizes.safe_borrow_mut(cx);
        let mut known_globals = HashMap::new();
        for global_size_data in sizes.0.values() {
            let url = global_size_data.url.as_str();
            let suffix = if global_size_data.is_zombie {
                "-zombie"
            } else {
                ""
            };
            let index = known_globals.entry(url).or_insert(0);
            *index += 1;
            for (interface, interface_data) in &global_size_data.interface_sizes {
                report(
                    path![
                        "dom",
                        "out-of-tree",
                        format!("url({url}){suffix}-{}", *index),
                        format!("{interface} [{}]", interface_data.count)
                    ],
                    ReportKind::ExplicitJemallocHeapSize,
                    interface_data.bytes,
                );
            }
        }
        sizes.0.clear();
    });

    // A note about possibly confusing terminology: the JS GC "heap" is allocated via
    // mmap/VirtualAlloc, which means it's not on the malloc "heap", so we use
    // `ExplicitNonHeapSize` as its kind.
    report(
        path!["gc-heap", "used"],
        ReportKind::ExplicitNonHeapSize,
        stats.gcHeapUsed,
    );

    report(
        path!["gc-heap", "unused"],
        ReportKind::ExplicitNonHeapSize,
        stats.gcHeapUnused,
    );

    report(
        path!["gc-heap", "admin"],
        ReportKind::ExplicitNonHeapSize,
        stats.gcHeapAdmin,
    );

    report(
        path!["gc-heap", "decommitted"],
        ReportKind::ExplicitNonHeapSize,
        stats.gcHeapDecommitted,
    );

    // SpiderMonkey uses the system heap, not jemalloc.
    report(
        path!["malloc-heap"],
        ReportKind::ExplicitSystemHeapSize,
        stats.mallocHeap,
    );

    report(
        path!["non-heap"],
        ReportKind::ExplicitNonHeapSize,
        stats.nonHeap,
    );
    reports
}

#[cfg(feature = "spidermonkey")]
pub(crate) struct StreamConsumer(*mut JSStreamConsumer);

#[cfg(feature = "spidermonkey")]
#[expect(unsafe_code)]
impl StreamConsumer {
    pub(crate) fn consume_chunk(&self, stream: &[u8]) -> bool {
        unsafe {
            let stream_ptr = stream.as_ptr();
            StreamConsumerConsumeChunk(self.0, stream_ptr, stream.len())
        }
    }

    pub(crate) fn stream_end(&self) {
        unsafe {
            StreamConsumerStreamEnd(self.0);
        }
    }

    pub(crate) fn stream_error(&self, error_code: JSErrNum) {
        unsafe {
            StreamConsumerStreamError(self.0, error_code as usize);
        }
    }

    pub(crate) fn note_response_urls(
        &self,
        maybe_url: Option<String>,
        maybe_source_map_url: Option<String>,
    ) {
        unsafe {
            let maybe_url = maybe_url.map(|url| CString::new(url).unwrap());
            let maybe_source_map_url = maybe_source_map_url.map(|url| CString::new(url).unwrap());

            let maybe_url_param = match maybe_url.as_ref() {
                Some(url) => url.as_ptr(),
                None => ptr::null(),
            };
            let maybe_source_map_url_param = match maybe_source_map_url.as_ref() {
                Some(url) => url.as_ptr(),
                None => ptr::null(),
            };

            StreamConsumerNoteResponseURLs(self.0, maybe_url_param, maybe_source_map_url_param);
        }
    }
}

#[cfg(feature = "spidermonkey")]
/// Implements the steps to compile webassembly response mentioned here
/// <https://webassembly.github.io/spec/web-api/#compile-a-potential-webassembly-response>
#[expect(unsafe_code)]
unsafe extern "C" fn consume_stream(
    cx: *mut RawJSContext,
    obj: HandleObject,
    _mime_type: MimeType,
    consumer: *mut JSStreamConsumer,
) -> bool {
    let mut cx = unsafe {
        // SAFETY: We are in SM hook
        JSContext::from_ptr(NonNull::new(cx).expect("JSContext should not be null in SM hook"))
    };
    let cx = &mut cx;
    let mut realm = CurrentRealm::assert(cx);
    let global = GlobalScope::from_current_realm(&mut realm);

    // Step 2.1 Upon fulfillment of source, store the Response with value unwrappedSource.
    if let Ok(unwrapped_source) =
        unsafe { root_from_handleobject::<Response>(cx, RustHandleObject::from_raw(obj)) }
    {
        // Step 2.2 Let mimeType be the result of extracting a MIME type from response’s header list.
        let mimetype = unwrapped_source.Headers(cx).extract_mime_type();

        // Step 2.3 If mimeType is not `application/wasm`, return with a TypeError and abort these substeps.
        if !&mimetype[..].eq_ignore_ascii_case(b"application/wasm") {
            throw_dom_exception(
                cx,
                &global,
                Error::Type(c"Response has unsupported MIME type".to_owned()),
            );
            return false;
        }

        // Step 2.4 If response is not CORS-same-origin, return with a TypeError and abort these substeps.
        match unwrapped_source.Type() {
            DOMResponseType::Basic | DOMResponseType::Cors | DOMResponseType::Default => {},
            _ => {
                throw_dom_exception(
                    cx,
                    &global,
                    Error::Type(c"Response.type must be 'basic', 'cors' or 'default'".to_owned()),
                );
                return false;
            },
        }

        // Step 2.5 If response’s status is not an ok status, return with a TypeError and abort these substeps.
        if !unwrapped_source.Ok() {
            throw_dom_exception(
                cx,
                &global,
                Error::Type(c"Response does not have ok status".to_owned()),
            );
            return false;
        }

        // Step 2.6.1 If response body is locked, return with a TypeError and abort these substeps.
        if unwrapped_source.is_locked() {
            throw_dom_exception(
                cx,
                &global,
                Error::Type(c"There was an error consuming the Response".to_owned()),
            );
            return false;
        }

        // Step 2.6.2 If response body is alreaady consumed, return with a TypeError and abort these substeps.
        if unwrapped_source.is_disturbed() {
            throw_dom_exception(
                cx,
                &global,
                Error::Type(c"Response already consumed".to_owned()),
            );
            return false;
        }

        let consumer1 = StreamConsumer(consumer);
        let Some(body_stream) = unwrapped_source.body() else {
            consumer1.stream_end();
            return true;
        };
        let consumer2 = StreamConsumer(consumer);
        let aborted = Rc::new(Cell::new(false));
        let aborted2 = aborted.clone();
        let reader = match body_stream.acquire_default_reader(cx) {
            Ok(reader) => reader,
            Err(error) => {
                throw_dom_exception(cx, &global, error);
                return false;
            },
        };

        reader.read_all_bytes(
            cx,
            Rc::new(move |_cx, bytes| {
                if !consumer1.consume_chunk(&bytes) {
                    aborted.set(true);
                } else {
                    consumer1.stream_end();
                }
            }),
            Rc::new(move |_cx, _v| {
                if aborted2.get() {
                    return;
                }
                consumer2.stream_error(JSErrNum::JSMSG_WASM_ERROR_CONSUMING_RESPONSE);
            }),
        );
    } else {
        // Step 3 Upon rejection of source, return with reason.
        throw_dom_exception(
            cx,
            &global,
            Error::Type(c"expected Response or Promise resolving to Response".to_owned()),
        );
        return false;
    }
    true
}

#[cfg(feature = "spidermonkey")]
#[expect(unsafe_code)]
unsafe extern "C" fn report_stream_error(cx: *mut RawJSContext, error_code: usize) {
    let mut cx = unsafe {
        // SAFETY: We are in SM hook
        JSContext::from_ptr(NonNull::new(cx).expect("JSContext should not be null in SM hook"))
    };
    let cx = &mut cx;

    let mut realm = CurrentRealm::assert(cx);
    let global = GlobalScope::from_current_realm(&mut realm);

    warn!("Error streaming to StreamConsumer: {:?}", unsafe {
        RUST_js_GetErrorMessage(ptr::null_mut(), error_code as u32)
    });

    throw_dom_exception(
        cx,
        &global,
        Error::Abort(Some("The operation was aborted.".to_owned())),
    );
}

#[cfg(feature = "spidermonkey")]
#[expect(unsafe_code)]
unsafe extern "C" fn invoke_script_environment_preparer(
    global: HandleObject,
    closure: *mut ScriptEnvironmentPreparer_Closure,
) {
    // SAFETY: always safe from a JS engine hook.
    let mut cx = unsafe { temp_cx() };
    let global = unsafe { GlobalScope::from_object(global.get()) };
    let mut realm = enter_auto_realm(&mut cx, &*global);
    let cx = &mut realm.current_realm();

    run_a_script::<DomTypeHolder, _, _>(cx, &global, |cx| {
        if unsafe { !RunScriptEnvironmentPreparerClosure(cx.raw_cx(), closure) } {
            report_pending_exception(cx);
        };
    });
}

#[cfg(feature = "spidermonkey")]
pub(crate) struct Runnable(*mut DispatchablePointer);

#[cfg(feature = "spidermonkey")]
#[expect(unsafe_code)]
unsafe impl Sync for Runnable {}
#[cfg(feature = "spidermonkey")]
#[expect(unsafe_code)]
unsafe impl Send for Runnable {}

#[cfg(feature = "spidermonkey")]
#[expect(unsafe_code)]
impl Runnable {
    fn run(&self, cx: &mut JSContext, maybe_shutting_down: Dispatchable_MaybeShuttingDown) {
        unsafe {
            DispatchableRun(cx, self.0, maybe_shutting_down);
        }
    }
}

/// `introductionType` values in SpiderMonkey TransitiveCompileOptions.
///
/// Value definitions are based on the SpiderMonkey Debugger API docs:
/// <https://firefox-source-docs.mozilla.org/js/Debugger/Debugger.Source.html#introductiontype>
// TODO: squish `scriptElement` <https://searchfox.org/mozilla-central/rev/202069c4c5113a1a9052d84fa4679d4c1b22113e/devtools/server/actors/source.js#199-201>
pub(crate) struct IntroductionType;
impl IntroductionType {
    /// `introductionType` for code passed to `eval`.
    pub const EVAL: &CStr = c"eval";
    pub const EVAL_STR: &str = "eval";

    /// `introductionType` for code evaluated by debugger.
    /// This includes code run via the devtools repl, even if the thread is not paused.
    pub const DEBUGGER_EVAL: &CStr = c"debugger eval";
    pub const DEBUGGER_EVAL_STR: &str = "debugger eval";

    /// `introductionType` for code passed to the `Function` constructor.
    pub const FUNCTION: &CStr = c"Function";
    pub const FUNCTION_STR: &str = "Function";

    /// `introductionType` for code loaded by worklet.
    pub const WORKLET: &CStr = c"Worklet";
    pub const WORKLET_STR: &str = "Worklet";

    /// `introductionType` for code assigned to DOM elements’ event handler IDL attributes as a string.
    pub const EVENT_HANDLER: &CStr = c"eventHandler";
    pub const EVENT_HANDLER_STR: &str = "eventHandler";

    /// `introductionType` for code belonging to `<script src="file.js">` elements.
    /// This includes `<script type="module" src="...">`.
    pub const SRC_SCRIPT: &CStr = c"srcScript";
    pub const SRC_SCRIPT_STR: &str = "srcScript";

    /// `introductionType` for code belonging to `<script>code;</script>` elements.
    /// This includes `<script type="module" src="...">`.
    pub const INLINE_SCRIPT: &CStr = c"inlineScript";
    pub const INLINE_SCRIPT_STR: &str = "inlineScript";

    /// `introductionType` for code belonging to scripts that *would* be `"inlineScript"` except that they were not
    /// part of the initial file itself.
    /// For example, scripts created via:
    /// - `document.write("<script>code;</script>")`
    /// - `var s = document.createElement("script"); s.text = "code";`
    pub const INJECTED_SCRIPT: &CStr = c"injectedScript";
    pub const INJECTED_SCRIPT_STR: &str = "injectedScript";

    /// `introductionType` for code that was loaded indirectly by being imported by another script
    /// using ESM static or dynamic imports.
    pub const IMPORTED_MODULE: &CStr = c"importedModule";
    pub const IMPORTED_MODULE_STR: &str = "importedModule";

    /// `introductionType` for code presented in `javascript:` URLs.
    pub const JAVASCRIPT_URL: &CStr = c"javascriptURL";
    pub const JAVASCRIPT_URL_STR: &str = "javascriptURL";

    /// `introductionType` for code passed to `setTimeout`/`setInterval` as a string.
    pub const DOM_TIMER: &CStr = c"domTimer";
    pub const DOM_TIMER_STR: &str = "domTimer";

    /// `introductionType` for web workers.
    /// FIXME: only documented in older(?) devtools user docs
    /// <https://firefox-source-docs.mozilla.org/devtools-user/debugger-api/debugger.source/index.html>
    pub const WORKER: &CStr = c"Worker";
    pub const WORKER_STR: &str = "Worker";
}
