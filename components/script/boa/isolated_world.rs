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
use js::dom::{PAGE_WORLD, set_world_policy, world_number, world_policy};
use js::jsapi::JSObject;
use js::realm::AutoRealm;
use js::rooted;
use script_bindings::principals::{ServoJSPrincipals, set_realm_principals};
use servo_url::MutableOrigin;

use crate::DomTypeHolder;
use crate::dom::bindings::codegen::Bindings::WindowBinding::Window_Binding;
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
    world_number(cx).is_some_and(|number| number != PAGE_WORLD)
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
