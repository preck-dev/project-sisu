/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::cell::RefCell;
use std::ops::Deref;
use std::thread::LocalKey;

use js::context::JSContext;
use js::conversions::{FromJSValConvertible, ToJSValConvertible};
use js::gc::Traceable;
// SpiderMonkey's: Boa has no engine callback for principals (see `principals.rs`).
#[cfg(feature = "spidermonkey")]
use js::glue::JSPrincipalsCallbacks;
// SpiderMonkey's: the arguments of a call. Boa's `call_html_constructor` takes `new.target` and a handle for the result.
#[cfg(feature = "spidermonkey")]
use js::jsapi::CallArgs;
use js::jsapi::JSObject;
use js::realm::CurrentRealm;
use js::rust::{HandleObject, MutableHandleObject};
#[cfg(not(feature = "spidermonkey"))]
use js::{dom::interface::JsValue, rust::MutableHandleValue};
use malloc_size_of::MallocSizeOf;
use servo_base::id::PipelineId;
use servo_constellation_traits::ScriptToConstellationChan;
use servo_url::{MutableOrigin, ServoUrl};

use crate::DomTypes;
use crate::codegen::PrototypeList;
use crate::conversions::DerivedFrom;
use crate::error::Error;
use crate::reflector::{DomObject, DomObjectWrap};
use crate::root::DomRoot;
use crate::settings_stack::StackEntry;
use crate::utils::ProtoOrIfaceArray;

/// Operations that can be invoked for a WebIDL interface against
/// a global object.
///
/// <https://github.com/mozilla/gecko-dev/blob/3fd619f47/dom/bindings/WebIDLGlobalNameHash.h#L24>
pub struct Interface {
    /// Define the JS object for this interface on the given global.
    pub define: fn(&mut JSContext, HandleObject),
    /// Returns true if this interface's conditions are met for the given global.
    pub enabled: fn(&mut JSContext, HandleObject) -> bool,
}

/// Operations that must be invoked from the generated bindings.
pub trait DomHelpers<D: DomTypes> {
    fn throw_dom_exception(cx: &mut JSContext, global: &D::GlobalScope, result: Error);

    /// The HTML element constructor of an interface that has `[HTMLConstructor]` (69 of them), which the HTML spec
    /// defines in terms of the custom element registry of the global, so `script` implements it (milestone 4).
    /// SpiderMonkey's takes the call's arguments and writes the result into them.
    #[cfg(feature = "spidermonkey")]
    fn call_html_constructor<T: DerivedFrom<D::Element> + DomObject>(
        cx: &mut JSContext,
        args: &CallArgs,
        global: &D::GlobalScope,
        proto_id: PrototypeList::ID,
        creator: unsafe fn(&mut JSContext, HandleObject, *mut ProtoOrIfaceArray),
    ) -> bool;

    /// The same on Boa (milestone 3, issue 11): `new_target` is the `this` of the native function, which
    /// `generic_constructor` has checked to be an object (the function was called with `new`), `creator` is the
    /// interface's `CreateInterfaceObjects`, and the result, the element's wrapper, is written to `rval`. It
    /// returns `false` with an exception pending when the algorithm fails (a `TypeError` for a `new.target` that is
    /// the interface's own constructor or that is not in the registry). `script_bindings::interface::get_desired_proto`
    /// finds `new_target.prototype`.
    #[cfg(not(feature = "spidermonkey"))]
    fn call_html_constructor<T: DerivedFrom<D::Element> + DomObject>(
        cx: &mut JSContext,
        new_target: &JsValue,
        global: &D::GlobalScope,
        proto_id: PrototypeList::ID,
        creator: fn(&mut JSContext, HandleObject),
        rval: MutableHandleValue,
    ) -> bool;

    /// The `WindowProxy` that `object` is the object of, or `None` if it is none.
    #[cfg(not(feature = "spidermonkey"))]
    fn window_proxy_of_object(object: *mut JSObject) -> Option<DomRoot<D::WindowProxy>>;

    fn settings_stack() -> &'static LocalKey<RefCell<Vec<StackEntry<D>>>>;

    #[cfg(feature = "spidermonkey")]
    fn principals_callbacks() -> &'static JSPrincipalsCallbacks;

    fn interface_map() -> &'static phf::Map<&'static [u8], Interface>;

    fn push_new_element_queue();
    fn pop_current_element_queue(cx: &mut JSContext);

    fn reflect_dom_object<T, U>(cx: &mut JSContext, obj: Box<T>, global: &U) -> DomRoot<T>
    where
        T: DomObject + DomObjectWrap<D>,
        U: DerivedFrom<D::GlobalScope>;

    fn report_pending_exception(cx: &mut CurrentRealm);
}

/// Operations that must be invoked from the generated bindings.
#[expect(unsafe_code)]
pub trait GlobalScopeHelpers<D: DomTypes>: DomObject + Sized {
    fn from_current_realm(realm: &'_ mut CurrentRealm) -> DomRoot<D::GlobalScope>;

    /// # Safety
    /// `obj` must point to a valid, non-null JSObject.
    unsafe fn from_object(obj: *mut JSObject) -> DomRoot<D::GlobalScope>;
    fn from_reflector(reflector: &impl DomObject) -> DomRoot<D::GlobalScope>;

    fn origin(&self) -> MutableOrigin;

    fn incumbent() -> Option<DomRoot<D::GlobalScope>>;

    fn perform_a_microtask_checkpoint(&self, cx: &mut JSContext);

    fn get_url(&self) -> ServoUrl;

    fn is_secure_context(&self) -> bool;

    fn pipeline_id(&self) -> PipelineId;

    fn script_to_constellation_chan(&self) -> ScriptToConstellationChan;
    fn entry() -> DomRoot<Self>;
}

pub trait ThreadTrustedPromiseHelpers<D: DomTypes> {
    type StackRoot;
    fn root(self, cx: &JSContext) -> Self::StackRoot;
}

pub trait HeapTracedPromiseHelpers<D: DomTypes> {
    type StackRoot;
    fn root(&self, cx: &JSContext) -> Self::StackRoot;
}

pub trait StackRootPromiseHelpers<D: DomTypes> {
    type HeapTraced;
    type ThreadTrusted: Send + ThreadTrustedPromiseHelpers<D, StackRoot = Self>;
    fn to_traced(&self) -> Self::HeapTraced;
    fn to_trusted(&self) -> Self::ThreadTrusted;
}

pub trait PromiseHelpers<D: DomTypes> {
    type StackRoot: FromJSValConvertible<Config = ()>
        + ToJSValConvertible
        + Deref<Target = D::Promise>
        + StackRootPromiseHelpers<D, HeapTraced = Self::HeapTraced>;
    type HeapTraced: Traceable
        + MallocSizeOf
        + Deref<Target = D::Promise>
        + HeapTracedPromiseHelpers<D, StackRoot = Self::StackRoot>;
    type ThreadTrusted;
    fn new_in_realm(cx: &mut CurrentRealm) -> Self::StackRoot;
    fn new(cx: &mut JSContext, global: &D::GlobalScope) -> Self::StackRoot;
    fn reject_error(&self, cx: &mut JSContext, error: Error);
    fn is_rejected(&self) -> bool;
    fn is_pending(&self) -> bool;
    fn is_fulfilled(&self) -> bool;
    fn resolve_native<T: ToJSValConvertible>(&self, cx: &mut JSContext, val: &T);
    fn reject_native<T: ToJSValConvertible>(&self, cx: &mut JSContext, val: &T);
}

pub trait DocumentHelpers {
    fn ensure_safe_to_run_script_or_layout(&self);
}

pub trait ServoInternalsHelpers {
    fn is_servo_internal(cx: &mut JSContext, global: HandleObject) -> bool;
}

pub trait TestBindingHelpers {
    fn condition_satisfied(cx: &mut JSContext, global: HandleObject) -> bool;
    fn condition_unsatisfied(cx: &mut JSContext, global: HandleObject) -> bool;
}

pub trait WebGL2RenderingContextHelpers {
    fn is_webgl2_enabled(cx: &mut JSContext, global: HandleObject) -> bool;
}

pub trait WindowHelpers {
    fn create_named_properties_object(
        cx: &mut JSContext,
        proto: HandleObject,
        object: MutableHandleObject,
    );
}

pub trait HasOrigin {
    fn origin(&self) -> MutableOrigin;
}
