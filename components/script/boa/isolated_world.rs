// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Isolated worlds of a page: realms beside the page's own, for the scripts of an extension (issue 2752,
//! `docs/design/extensions.md`, section 2).
//!
//! The global object of such a realm is a second wrapper of the page's `Window`, so both worlds have the one document,
//! and neither sees the properties, the prototypes or the scripts of the other. The realm has principals and a content
//! security policy of its own.
//!
//! **Nothing in the browser makes one yet**, only the tests (`test_window`). Section 2.3 of the document lists where the
//! two worlds still meet, and `tests/unit/script/isolated_worlds.rs` has a test for each. No extension may be given
//! such a world before they are mended.

use std::ptr;
use std::rc::Rc;

use content_security_policy::{CheckResult, CspList, Element as CspElement, InlineCheckType};
use js::context::JSContext;
use js::dom::{PAGE_WORLD, existing_wrapper, set_world_policy, world_number, world_policy};
use js::jsapi::JSObject;
use js::jsval::NullValue;
use js::realm::AutoRealm;
use js::rooted;
use js::rust::{HandleValue, MutableHandleValue};
use script_bindings::js::JS_ClearPendingException;
use script_bindings::principals::{ServoJSPrincipals, set_realm_principals};
use servo_url::MutableOrigin;

use crate::DomTypeHolder;
use crate::dom::bindings::codegen::Bindings::WindowBinding::Window_Binding;
use crate::dom::bindings::inheritance::Castable;
use crate::dom::bindings::structuredclone;
use crate::dom::globalscope::GlobalScope;
use crate::dom::window::Window;

/// Makes a new isolated world beside the page of `window`, whose scripts run for `origin` and under `policy`, and
/// returns its number. The window keeps it: `js::dom::existing_wrapper` finds its global object by the number.
pub(crate) fn new_isolated_world(
    cx: &mut JSContext,
    window: &Window,
    origin: &MutableOrigin,
    policy: CspList,
) -> u32 {
    rooted!(&in(cx) let mut global = ptr::null_mut::<JSObject>());
    Window_Binding::WrapInIsolatedWorld::<DomTypeHolder>(cx, window, global.handle_mut());
    let mut realm = AutoRealm::new_from_handle(cx, global.handle());
    set_realm_principals(&mut realm, &ServoJSPrincipals::new::<DomTypeHolder>(origin));
    set_world_policy(&mut realm, Rc::new(policy));
    world_number(&mut realm).expect("the realm was made a world")
}

/// Whether the isolated world that is running may compile `source` (`eval`, `Function`, a string given to a timer).
/// `None` if the current realm is no isolated world: the page's policy decides then.
pub(crate) fn allows_strings(cx: &mut JSContext, source: &str) -> Option<bool> {
    ask_the_policy(cx, |policy| policy.is_js_evaluation_allowed(source).0)
}

/// Whether the isolated world that is running may compile WebAssembly. `None` as for [`allows_strings`].
pub(crate) fn allows_wasm(cx: &mut JSContext) -> Option<bool> {
    ask_the_policy(cx, |policy| policy.is_wasm_evaluation_allowed().0)
}

/// Whether the realm that is running is an isolated world, and not a page's or a worker's.
///
/// Trusted types are not asked of one, whatever its policy says: there is one default policy for each `Window`, a
/// function of the page, which would read and could change what an extension's script writes.
pub(crate) fn is_running(cx: &mut JSContext) -> bool {
    current(cx) != PAGE_WORLD
}

/// The number of the world that is running. Every realm that is no isolated world counts as the page's.
pub(crate) fn current(cx: &mut JSContext) -> u32 {
    world_number(cx).unwrap_or(PAGE_WORLD)
}

/// Gives the world that is running a structured clone of `value`, an object of the world `world` of `global`, or
/// `null` if it cannot be cloned or `global` has no such world. No exception is left behind: it would be an object of
/// the other world.
pub(crate) fn clone_from(
    cx: &mut JSContext,
    global: &GlobalScope,
    world: u32,
    value: HandleValue,
    mut retval: MutableHandleValue,
) {
    retval.set(NullValue());
    // Only a window has more than one world.
    let Some(of_the_value) = global
        .downcast::<Window>()
        .and_then(|window| existing_wrapper(window, world))
    else {
        return;
    };
    let written = {
        // In the value's own world: what the engine makes for a getter or a trap of the value, such as the array of
        // arguments for a proxy, would otherwise hand it this world.
        let mut realm = AutoRealm::new(cx, of_the_value);
        let written = structuredclone::write(&mut realm, value, None);
        if written.is_err() {
            JS_ClearPendingException(&mut realm);
        }
        written
    };
    let Ok(data) = written else {
        return;
    };
    if structuredclone::read_in_current_realm(cx, global, data, retval.reborrow()).is_err() {
        JS_ClearPendingException(cx);
        retval.set(NullValue());
    }
}

/// Whether the isolated world that is running may give `element` the inline script or style `source`. `None` as for
/// [`allows_strings`]. What is allowed runs in the page's world, as every script of an element does.
pub(crate) fn allows_inline(
    cx: &mut JSContext,
    element: &CspElement,
    type_: InlineCheckType,
    source: &str,
) -> Option<bool> {
    ask_the_policy(cx, |policy| {
        policy
            .should_elements_inline_type_behavior_be_blocked(element, type_, source)
            .0
    })
}

/// A world without a policy is allowed nothing. What the policy refuses is not reported: a report is an event in the
/// page, which would tell it of the extension.
fn ask_the_policy(cx: &mut JSContext, ask: impl FnOnce(&CspList) -> CheckResult) -> Option<bool> {
    if !is_running(cx) {
        return None;
    }
    Some(world_policy::<CspList>(cx).is_some_and(|policy| ask(&policy) == CheckResult::Allowed))
}
