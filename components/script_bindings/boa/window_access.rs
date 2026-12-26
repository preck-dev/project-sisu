// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Whether script of the current realm may reach a `Window` of another realm, on Boa: the host's half of the
//! boundary between origins (decision D3 of `docs/design/boa-swap/milestone-5.md`). The window proxy and the
//! `this` check of the generated members ask it (`js::dom::set_window_access_check`), which the `Wrap` of a
//! `Window` sets.
//!
//! The answer is HTML's `IsPlatformObjectSameOrigin`, as `proxyhandler.rs` gives it on SpiderMonkey: same
//! origin-domain of the principals of the two realms. A realm without principals reaches no other, and no other
//! reaches it.

use js::context::JSContext;
use js::dom::interface::{Context, JsObject, JsResult, native_call};
use js::error::throw_type_error;
use js::interop::object_to_pointer;
use js::realm::{AutoRealm, CurrentRealm};
use js::rooted;

use crate::DomTypes;
use crate::error::Error;
use crate::interfaces::{DomHelpers, GlobalScopeHelpers};
use crate::principals::realm_principals;

/// `Ok` if the current realm may reach the window whose global object is `target`, and otherwise the
/// `SecurityError` of the current realm.
pub fn check<D: DomTypes>(context: &mut Context, target: Option<&JsObject>) -> JsResult<()> {
    native_call(context, |cx| {
        if !target.is_some_and(|target| same_origin_domain(cx, target)) {
            // A realm without principals is no page's: it may have no global that could make a `DOMException`.
            if realm_principals(cx).is_none() {
                throw_type_error(cx, c"this window may not be reached from here");
                return;
            }
            let mut realm = CurrentRealm::assert(cx);
            let global = D::GlobalScope::from_current_realm(&mut realm);
            let error = Error::Security(Some("This window is of another origin".into()));
            <D as DomHelpers<D>>::throw_dom_exception(&mut realm, &global, error);
        }
    })
}

fn same_origin_domain(cx: &mut JSContext, target: &JsObject) -> bool {
    let Some(subject) = realm_principals(cx) else {
        return false;
    };
    rooted!(&in(cx) let target = object_to_pointer(cx, target));
    let mut realm = AutoRealm::new_from_handle(cx, target.handle());
    let Some(object) = realm_principals(&mut realm) else {
        return false;
    };
    subject.origin().same_origin_domain(&object.origin())
}
