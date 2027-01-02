/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Base classes to work with IDL callbacks.

use std::default::Default;
use std::ffi::CStr;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::ptr::NonNull;
use std::rc::Rc;

use js::context::JSContext;
use js::jsapi::{GetNonCCWObjectGlobal, Heap, IsCallable, JSObject};
use js::jsval::{JSVal, NullValue, ObjectValue, UndefinedValue};
use js::realm::AutoRealm;
use js::rust::wrappers2::{EnterRealm, JS_WrapObject, LeaveRealm};
use js::rust::{HandleObject, MutableHandleValue};

use crate::codegen::GenericBindings::WindowBinding::Window_Binding::WindowMethods;
use crate::error::{Error, Fallible};
use crate::interfaces::{DocumentHelpers, DomHelpers, GlobalScopeHelpers};
use crate::js::JS_GetProperty;
use crate::permanent_root::PermanentRoot;
use crate::reflector::DomObject;
use crate::root::Dom;
use crate::settings_stack::{run_a_callback, run_a_script};
use crate::{DomTypes, cformat};

pub trait ThisReflector {
    fn jsobject(&self) -> *mut JSObject;
}

/// Try to obtain a Window object from a callback target.
/// This Window may be different than the callback's associated global if the
/// owner has been adopted into a different realm than it was created in.
/// As such, the default implementation should be used for any callback target
/// that cannot be adopted (i.e. is not a descendant of Node).
pub trait OwnerWindow<D: DomTypes> {
    fn owner_window(&self) -> Option<crate::root::DomRoot<D::Window>> {
        None
    }
}

impl<T: DomObject> ThisReflector for T {
    fn jsobject(&self) -> *mut JSObject {
        self.reflector().get_jsobject().get()
    }
}

impl ThisReflector for HandleObject<'_> {
    fn jsobject(&self) -> *mut JSObject {
        self.get()
    }
}

impl<D: DomTypes> OwnerWindow<D> for HandleObject<'_> {}

/// The exception handling used for a call.
#[derive(Clone, Copy, PartialEq)]
pub enum ExceptionHandling {
    /// Report any exception and don't throw it to the caller code.
    Report,
    /// Throw any exception to the caller code.
    Rethrow,
}

/// A WebIDL callback that is treated as a GC root.
pub struct RootedCallback<T>(Rc<(T, PermanentRoot)>);

impl<D: DomTypes, T: HasCallbackHolder<D = D>> RootedCallback<T> {
    /// Create a new [TracedCallback] value from this rooted callback.
    pub fn to_traced(&self) -> TracedCallback<T>
    where
        T: for<'a> From<&'a CallbackObject<D>>,
    {
        let mut duplicate = Rc::new(T::from(self.callback_holder()));
        // Note: callback cannot be moved after calling init.
        match Rc::get_mut(&mut duplicate) {
            Some(ref mut callback) => unsafe {
                callback
                    .callback_holder_mut()
                    .init_callback(self.callback())
            },
            None => unreachable!(),
        };
        TracedCallback(duplicate)
    }
}

impl<T> Clone for RootedCallback<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

// On Boa a rooted callback reports its callback to the collector itself: SpiderMonkey's `trace_field!` reaches
// it by a method call through `Deref`, which Boa's `mark` cannot do (`js::trace_field!`).
#[cfg(not(feature = "spidermonkey"))]
unsafe impl<T: crate::JSTraceable> crate::JSTraceable for RootedCallback<T> {
    js::custom_trace!(this, mark, {
        mark(&this.0.0);
    });
}

#[cfg(not(feature = "spidermonkey"))]
js::impl_finalize!([<T>] [] RootedCallback<T>);

impl<T> std::ops::Deref for RootedCallback<T> {
    type Target = T;
    fn deref(&self) -> &Self::Target {
        &self.0.0
    }
}

impl<T: js::conversions::ToJSValConvertible> js::conversions::ToJSValConvertible
    for RootedCallback<T>
{
    fn to_jsval(&self, cx: &mut JSContext, rval: MutableHandleValue<'_>) {
        self.0.0.to_jsval(cx, rval)
    }
}

#[cfg_attr(crown, crown::unrooted_must_root_lint::must_root)]
#[cfg_attr(feature = "spidermonkey", derive(JSTraceable))]
#[derive(MallocSizeOf, PartialEq)]
/// A WebIDL callback value that can only be stored in locations that are
/// traced by the GC.
pub struct TracedCallback<T>(#[conditional_malloc_size_of] Rc<T>);

// On Boa the collector has no `Trace` for `Rc<T>`, so the callback is reported by hand, as `RootedCallback`'s is
// above: a `TracedCallback` in a field of a DOM object keeps its function alive for as long as the object lives,
// and not longer (it holds no `PermanentRoot`: that is the difference from a `RootedCallback`).
#[cfg(not(feature = "spidermonkey"))]
unsafe impl<T: crate::JSTraceable> crate::JSTraceable for TracedCallback<T> {
    js::custom_trace!(this, mark, {
        mark(&*this.0);
    });
}

#[cfg(not(feature = "spidermonkey"))]
js::impl_finalize!([<T>] [] TracedCallback<T>);

impl<T: crate::JSTraceable> js::gc::Rootable for TracedCallback<T> {}

impl<T: js::conversions::ToJSValConvertible> js::conversions::ToJSValConvertible
    for TracedCallback<T>
{
    fn to_jsval(&self, cx: &mut JSContext, rval: MutableHandleValue<'_>) {
        self.0.to_jsval(cx, rval)
    }
}

impl<T> Clone for TracedCallback<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T> std::ops::Deref for TracedCallback<T> {
    type Target = T;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

#[expect(unsafe_code)]
pub(crate) unsafe fn create_callback_rooted<D: DomTypes, T: HasCallbackHolder<D = D>>(
    cx: &JSContext,
    obj: T,
    callback: *mut JSObject,
) -> RootedCallback<T> {
    unsafe {
        RootedCallback::from_parts(cx, obj, callback, |obj| {
            obj.callback_holder_mut().init_callback(callback);
            #[cfg(not(feature = "spidermonkey"))]
            obj.callback_holder_mut().set_giver_of_window_proxy(cx);
        })
    }
}

impl<T> RootedCallback<T> {
    /// What `create_callback_rooted` does that does not name `D`, so that a test build with no `DomTypes` makes
    /// callbacks too: `init` stores `function` in the value after it is in its `Rc` (a `Heap` cannot move once it
    /// holds a pointer), and the function is rooted for as long as the callback lives.
    ///
    /// # Safety
    /// `function` must point to a live object, and `init` must store it in `value`.
    #[doc(hidden)]
    pub unsafe fn from_parts(
        cx: &JSContext,
        value: T,
        function: *mut JSObject,
        init: impl FnOnce(&mut T),
    ) -> Self {
        let mut ret = Rc::new((value, PermanentRoot::default()));
        let (value, permanent_root) = Rc::get_mut(&mut ret).unwrap();
        init(value);
        unsafe { permanent_root.init(cx, function, c"Callback::root") };
        RootedCallback(ret)
    }
}

impl<T> TracedCallback<T> {
    /// What `RootedCallback::to_traced` does that does not name `D`: `init` stores the function in the value
    /// after it is in its `Rc`.
    #[doc(hidden)]
    pub fn from_parts(value: T, init: impl FnOnce(&mut T)) -> Self {
        let mut duplicate = Rc::new(value);
        match Rc::get_mut(&mut duplicate) {
            Some(value) => init(value),
            None => unreachable!(),
        };
        TracedCallback(duplicate)
    }
}

impl<T: CallbackContainer + HasCallbackHolder> TracedCallback<T> {
    pub fn root(&self, cx: &JSContext) -> RootedCallback<T> {
        // Safety: the callback pointer is valid at this point.
        unsafe { T::new(cx, self.callback()) }
    }
}

/// A common base class for representing IDL callback function and
/// callback interface types.
#[derive(JSTraceable, MallocSizeOf)]
#[cfg_attr(crown, crown::unrooted_must_root_lint::must_root)]
pub struct CallbackObject<D: DomTypes> {
    /// The underlying `JSObject`.
    #[ignore_malloc_size_of = "measured by mozjs"]
    callback: Heap<*mut JSObject>,
    /// The ["callback context"], that is, the global to use as incumbent
    /// global when calling the callback.
    ///
    /// Looking at the WebIDL standard, it appears as though there would always
    /// be a value here, but [sometimes] callback functions are created by
    /// hand-waving without defining the value of the callback context, and
    /// without any JavaScript code on the stack to grab an incumbent global
    /// from.
    ///
    /// ["callback context"]: https://heycam.github.io/webidl/#dfn-callback-context
    /// [sometimes]: https://github.com/whatwg/html/issues/2248
    incumbent: Option<Dom<D::GlobalScope>>,
}

impl<D: DomTypes> CallbackObject<D> {
    fn new_from_existing(other: &CallbackObject<D>) -> Self {
        Self {
            callback: Heap::default(),
            incumbent: other.incumbent.clone(),
        }
    }

    fn new_with_exterior_root() -> Self {
        Self {
            callback: Heap::default(),
            incumbent: D::GlobalScope::incumbent().map(|i| Dom::from_ref(&*i)),
        }
    }

    pub fn get(&self) -> *mut JSObject {
        self.callback.get()
    }

    /// The object whose realm the callback is called in, and whose global is told of its exceptions: the callback
    /// itself.
    #[cfg(feature = "spidermonkey")]
    pub fn realm_object(&self) -> *mut JSObject {
        self.callback.get()
    }

    /// The object whose realm the callback is called in, and whose global is told of its exceptions: the callback
    /// itself, but for a window proxy the global of whoever gave it. Boa has no wrapper in that page's realm, and
    /// the realm of the proxy's own window would be allowed to read it (the boundary between origins).
    #[cfg(not(feature = "spidermonkey"))]
    pub fn realm_object(&self) -> *mut JSObject {
        match self.incumbent.as_deref() {
            Some(incumbent) if js::dom::is_window_proxy(self.callback.get()) => {
                incumbent.reflector().get_jsobject().get()
            },
            _ => self.callback.get(),
        }
    }

    /// Makes the page whose member is converting a window proxy to a callback the one that gave it: the current
    /// realm, where SpiderMonkey makes its wrapper. The stack of settings objects does not say it in every case.
    #[cfg(not(feature = "spidermonkey"))]
    #[expect(unsafe_code)]
    fn set_giver_of_window_proxy(&mut self, cx: &JSContext) {
        if !js::dom::is_window_proxy(self.callback.get()) {
            return;
        }
        // SAFETY: nothing else uses the thread's context here.
        let global = unsafe { js::rust::wrappers2::CurrentGlobalOrNull(cx) };
        if !global.is_null() {
            // SAFETY: the global of the current realm is alive.
            let global = unsafe { D::GlobalScope::from_object(global) };
            self.incumbent = Some(Dom::from_ref(&*global));
        }
    }

    #[expect(unsafe_code)]
    unsafe fn init_callback(&mut self, callback: *mut JSObject) {
        self.callback.set(callback);
    }
}

impl<D: DomTypes> PartialEq for CallbackObject<D> {
    fn eq(&self, other: &CallbackObject<D>) -> bool {
        self.callback.get() == other.callback.get()
    }
}

/// A type which can obtain a reference to a CallbackObject member.
pub trait HasCallbackHolder {
    type D: DomTypes;

    /// Returns the underlying `CallbackObject`.
    fn callback_holder(&self) -> &CallbackObject<Self::D>;
    /// Returns the underlying `CallbackObject`.
    fn callback_holder_mut(&mut self) -> &mut CallbackObject<Self::D>;

    /// Returns the underlying `JSObject`.
    fn callback(&self) -> *mut JSObject {
        self.callback_holder().get()
    }
}

/// A trait to be implemented by concrete IDL callback function and
/// callback interface types.
pub trait CallbackContainer {
    /// Create a new rooted CallbackContainer object for the given `JSObject`.
    ///
    /// # Safety
    /// `callback` must point to a valid, non-null JSObject.
    unsafe fn new(cx: &JSContext, callback: *mut JSObject) -> RootedCallback<Self>
    where
        Self: Sized;
}

/// A common base class for representing IDL callback function types.
#[derive(JSTraceable, MallocSizeOf, PartialEq)]
#[cfg_attr(crown, crown::unrooted_must_root_lint::must_root)]
pub struct CallbackFunction<D: DomTypes> {
    object: CallbackObject<D>,
}

impl<'a, D: DomTypes> From<&'a CallbackObject<D>> for CallbackFunction<D> {
    fn from(object: &'a CallbackObject<D>) -> Self {
        Self {
            object: CallbackObject::new_from_existing(object),
        }
    }
}

impl<D: DomTypes> CallbackFunction<D> {
    /// Create a new `CallbackFunction` for this object, with rooting provided
    /// by the caller.
    pub(crate) fn new_with_exterior_root() -> Self {
        Self {
            object: CallbackObject::new_with_exterior_root(),
        }
    }
}

impl<D: DomTypes> HasCallbackHolder for CallbackFunction<D> {
    type D = D;
    /// Returns the underlying `CallbackObject`.
    fn callback_holder(&self) -> &CallbackObject<D> {
        &self.object
    }

    fn callback_holder_mut(&mut self) -> &mut CallbackObject<D> {
        &mut self.object
    }
}

/// A common base class for representing IDL callback interface types.
#[derive(JSTraceable, MallocSizeOf, PartialEq)]
#[cfg_attr(crown, crown::unrooted_must_root_lint::must_root)]
pub struct CallbackInterface<D: DomTypes> {
    object: CallbackObject<D>,
}

impl<'a, D: DomTypes> From<&'a CallbackObject<D>> for CallbackInterface<D> {
    fn from(object: &'a CallbackObject<D>) -> Self {
        Self {
            object: CallbackObject::new_from_existing(object),
        }
    }
}

impl<D: DomTypes> HasCallbackHolder for CallbackInterface<D> {
    type D = D;
    /// Returns the underlying `CallbackObject`.
    fn callback_holder(&self) -> &CallbackObject<D> {
        &self.object
    }

    fn callback_holder_mut(&mut self) -> &mut CallbackObject<D> {
        &mut self.object
    }
}

impl<D: DomTypes> CallbackInterface<D> {
    /// Create a new CallbackInterface object with rooting provided by the caller.
    pub(crate) fn new_with_exterior_root() -> Self {
        Self {
            object: CallbackObject::new_with_exterior_root(),
        }
    }

    /// Returns the property with the given `name`, if it is a callable object,
    /// or an error otherwise.
    pub fn get_callable_property(&self, cx: &mut JSContext, name: &CStr) -> Fallible<JSVal> {
        get_callable_property_of(cx, self.callback_holder().get(), name)
    }
}

/// Returns the property with the given `name` of `callback`, if it is a callable object, or an error otherwise: what
/// `CallbackInterface::get_callable_property` does, for a callback that is a bare object (the tests of the generated
/// text have no `D`).
pub fn get_callable_property_of(
    cx: &mut JSContext,
    callback: *mut JSObject,
    name: &CStr,
) -> Fallible<JSVal> {
    rooted!(&in(cx) let mut callable = UndefinedValue());
    rooted!(&in(cx) let obj = callback);
    unsafe {
        if !JS_GetProperty(cx, obj.handle(), name, callable.handle_mut()) {
            return Err(Error::JSFailed);
        }

        if !callable.is_object() || !IsCallable(callable.to_object()) {
            return Err(Error::Type(cformat!(
                "The value of the {} property is not callable",
                name.to_string_lossy()
            )));
        }
    }
    Ok(callable.get())
}

/// Wraps the reflector for `p` into the realm of `cx`.
pub(crate) fn wrap_call_this_value<T: ThisReflector>(
    cx: &mut JSContext,
    p: &T,
    mut rval: MutableHandleValue,
) -> bool {
    rooted!(&in(cx) let mut obj = p.jsobject());

    if obj.is_null() {
        rval.set(NullValue());
        return true;
    }

    unsafe {
        if !JS_WrapObject(cx, obj.handle_mut()) {
            return false;
        }
    }

    rval.set(ObjectValue(*obj));
    true
}

/// What `call_setup` does around the call that does not name `D`: it enters the realm of the callback, runs `f`,
/// leaves the realm again and, if the exception is to be reported (`ExceptionHandling::Report`), hands it to
/// `report`, which is given the context after the realm is left. (The standard's steps 10 to 12 of
/// <https://webidl.spec.whatwg.org/#es-invoking-callback-functions>.)
///
/// This is the engine's half of `call_setup`, so that it can be tested without a `DomTypes`: the generated
/// callbacks call `call_setup`, which calls this.
///
/// If `f` panics, the realm is left before the panic goes on: on Boa what `EnterRealm` gives holds the realm that was
/// left, and its window would outlive the thread's heap (issue #2752).
///
/// # Safety
/// `callback` must point to a live object, which stays alive (rooted) for the call.
#[doc(hidden)]
pub unsafe fn in_callback_realm<R>(
    cx: &mut JSContext,
    callback: *mut JSObject,
    handling: ExceptionHandling,
    report: impl FnOnce(&mut JSContext),
    f: impl FnOnce(&mut JSContext) -> R,
) -> R {
    let old_realm = unsafe { EnterRealm(cx, callback) };
    let result = catch_unwind(AssertUnwindSafe(|| f(cx)));
    unsafe {
        LeaveRealm(cx, old_realm);
    }
    let result = result.unwrap_or_else(|panic| resume_unwind(panic));
    if handling == ExceptionHandling::Report {
        report(cx);
    }
    result
}

/// A function wrapper that performs whatever setup we need to safely make a call.
///
/// <https://webidl.spec.whatwg.org/#es-invoking-callback-functions>
pub(crate) fn call_setup<D: DomTypes, T: HasCallbackHolder<D = D>, R>(
    cx: &mut JSContext,
    callback: &T,
    owner_window: Option<&D::Window>,
    handling: ExceptionHandling,
    f: impl FnOnce(&mut JSContext) -> R,
) -> R {
    if let Some(window) = owner_window {
        window.Document().ensure_safe_to_run_script_or_layout();
    }

    // The global for reporting exceptions. This is the global object of the
    // (possibly wrapped) callback object.
    let realm_object = callback.callback_holder().realm_object();
    let global = unsafe { D::GlobalScope::from_object(realm_object) };
    let global = &global;
    // The global object of the callback's own realm. Not that of `global`: in an isolated world that one is the
    // page's. Taken before the call, because on Boa a listener that is a plain object has the realm of its
    // prototypes, and the call can change those.
    // SAFETY: the callback is alive, and nothing else uses the thread's context here.
    rooted!(&in(cx) let realm_global = unsafe { GetNonCCWObjectGlobal(realm_object) });
    let realm_global = realm_global.handle();

    // Step 8: Prepare to run script with relevant settings.
    run_a_script::<D, R, _>(cx, global, move |cx| {
        let actual_callback = || {
            // SAFETY: the callback is rooted by the callback's holder, which `callback` borrows.
            unsafe {
                in_callback_realm(
                    cx,
                    realm_object,
                    handling,
                    |cx| {
                        // In the callback's realm, or the page would be given the error of an isolated world as
                        // its own.
                        let object =
                            NonNull::new(realm_global.get()).expect("a realm has a global");
                        let mut realm = AutoRealm::new(cx, object);
                        let cx = &mut realm.current_realm();
                        <D as DomHelpers<D>>::report_pending_exception(cx);
                    },
                    f,
                )
            }
        };
        if let Some(incumbent_global) = callback.callback_holder().incumbent.as_deref() {
            // Step 9: Prepare to run a callback with stored settings.
            run_a_callback::<D, R>(incumbent_global, actual_callback)
        } else {
            actual_callback()
        }
    }) // Step 14.2: Clean up after running script with relevant settings.
}
