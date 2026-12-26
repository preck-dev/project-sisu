/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::cell::RefCell;

use js::jsapi::GetScriptedCallerGlobal;
#[cfg(feature = "spidermonkey")]
use js::jsapi::JSTracer;
use js::rust::Runtime;
use script_bindings::settings_stack::*;

// use script_bindings::interfaces::{DomHelpers, GlobalScopeHelpers};
use crate::dom::bindings::root::DomRoot;
#[cfg(feature = "spidermonkey")]
use crate::dom::bindings::trace::JSTraceable;
use crate::dom::globalscope::GlobalScope;

thread_local!(pub(super) static STACK: RefCell<Vec<StackEntry<crate::DomTypeHolder>>> = const {
    RefCell::new(Vec::new())
});

/// Traces the script settings stack.
// SpiderMonkey's: its tracer visits the roots of the thread. On Boa the stack holds `Dom`s, which are counted
// handles, and a handle outside the heap is a root (`boa/runtime/script_runtime.rs`).
#[cfg(feature = "spidermonkey")]
pub(crate) unsafe fn trace(tracer: *mut JSTracer) {
    STACK.with(|stack| {
        unsafe { stack.borrow().trace(tracer) };
    })
}

/// Boa: empties the stack of a thread that is at its end. An entry is pushed for the time a script runs, and a panic
/// in the script leaves it there, with its handle to the global.
#[cfg(not(feature = "spidermonkey"))]
pub(crate) fn clear() {
    // Taken out first, so that the stack is not borrowed while the handles are dropped.
    drop(STACK.take());
}

pub(crate) fn is_execution_stack_empty() -> bool {
    STACK.with(|stack| stack.borrow().is_empty())
}

/// Returns the ["entry"] global object.
/// Panics if there is no valid entry object on the stack.
///
/// ["entry"]: https://html.spec.whatwg.org/multipage/#entry
pub(crate) fn entry_global() -> DomRoot<GlobalScope> {
    maybe_entry_global().unwrap()
}

/// Returns the ["entry"] global object, if it exists.
///
/// ["entry"]: https://html.spec.whatwg.org/multipage/#entry
pub(crate) fn maybe_entry_global() -> Option<DomRoot<GlobalScope>> {
    STACK.with(|stack| {
        stack
            .borrow()
            .iter()
            .rev()
            .find(|entry| entry.kind == StackEntryKind::Entry)
            .map(|entry| DomRoot::from_ref(&*entry.global))
    })
}

/// Returns the ["incumbent"] global object.
///
/// ["incumbent"]: https://html.spec.whatwg.org/multipage/#incumbent
pub(crate) fn incumbent_global() -> Option<DomRoot<GlobalScope>> {
    // https://html.spec.whatwg.org/multipage/#incumbent-settings-object

    // Step 1, 3: See what the JS engine has to say. If we've got a scripted
    // caller override in place, the JS engine will lie to us and pretend that
    // there's nothing on the JS stack, which will cause us to check the
    // incumbent script stack below.
    unsafe {
        let Some(cx) = Runtime::get() else {
            // It's not meaningful to return a global object if the runtime
            // no longer exists.
            return None;
        };
        let global = GetScriptedCallerGlobal(cx.as_ptr());
        if !global.is_null() {
            return Some(GlobalScope::from_object(global));
        }
    }

    // Step 2: nothing from the JS engine. Let's use whatever's on the explicit stack.
    STACK.with(|stack| {
        stack
            .borrow()
            .last()
            .map(|entry| DomRoot::from_ref(&*entry.global))
    })
}
