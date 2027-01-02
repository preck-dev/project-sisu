/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::sync::Arc;
use std::{ffi, ptr, slice};

use js::context::JSContext;
// SpiderMonkey's text names it; the string conversions on Boa are in `mod strings`.
#[cfg(feature = "spidermonkey")]
use js::conversions::jsstr_to_string;
use js::conversions::{ConversionResult, FromJSValConvertible, ToJSValConvertible};
use js::error::throw_type_error;
// SpiderMonkey's: its proxy machinery (reserved slots and the family of a proxy handler); Boa's is `js::dom::proxy` (issue 20).
#[cfg(feature = "spidermonkey")]
use js::glue::{
    GetProxyHandlerExtra, GetProxyReservedSlot, IsProxyHandlerFamily, IsWrapper, JS_GetReservedSlot,
};
use js::jsapi::{Heap, JSObject, JSString};
// SpiderMonkey's: Boa's `windowproxy_from_handlevalue` (below) asks the host which object is a window proxy.
#[cfg(feature = "spidermonkey")]
use js::jsapi::{IsWindowProxy, JS_DeprecatedStringHasLatin1Chars};
use js::jsval::{ObjectValue, StringValue, UndefinedValue};
use js::rust::wrappers2::{IsArrayObject, JS_NewUCStringCopyN};
// SpiderMonkey's: the characters of its strings (the string conversions on Boa are in `mod strings`), and the
// object behind a wrapper of another compartment (Boa has one wrapper for each world, `js::dom`).
#[cfg(feature = "spidermonkey")]
use js::rust::wrappers2::{
    JS_GetLatin1StringCharsAndLength, JS_GetTwoByteStringCharsAndLength, JS_NewStringCopyN,
    UnwrapObjectDynamic,
};
use js::rust::{HandleId, HandleObject, HandleValue, MutableHandleValue};
// SpiderMonkey's: its proxy machinery (the class of an object and whether it is a DOM object); Boa's is `js::dom::proxy` (issue 20).
#[cfg(feature = "spidermonkey")]
use js::rust::{ToString, get_object_class, is_dom_class, is_dom_object, maybe_wrap_value};
use keyboard_types::Modifiers;
use num_traits::Float;

use crate::JSTraceable;
use crate::codegen::GenericBindings::EventModifierInitBinding::EventModifierInit;
use crate::codegen::PrototypeList;
use crate::error::{Error, Fallible};
use crate::inheritance::Castable;
use crate::js::JS_GetProperty;
use crate::num::Finite;
use crate::reflector::{DomObject, Reflector};
use crate::root::{Dom, DomRoot};
use crate::str::{BorrowedDOMString, ByteString, CodeUnits, DOMString, USVString, to_js_string};
use crate::trace::RootedTraceableBox;
use crate::utils::DOMClass;
// SpiderMonkey's class of a DOM object; Boa has none.
#[cfg(feature = "spidermonkey")]
use crate::utils::DOMJSClass;

/// A trait to check whether a given `JSObject` implements an IDL interface.
pub trait IDLInterface {
    /// Returns whether the given DOM class derives that interface.
    fn derives(_: &'static DOMClass) -> bool;

    /// The concrete type represented by this interface instance.
    const PROTO_ID: PrototypeList::ID;

    /// First prototype ID in the DFS-ordered range for this interface and its descendants.
    const PROTO_FIRST: u16 = 0;
    /// Last prototype ID in the DFS-ordered range for this interface and its descendants.
    const PROTO_LAST: u16 = u16::MAX;
}

/// A trait to mark an IDL interface as deriving from another one.
pub trait DerivedFrom<T: Castable>: Castable {}

// http://heycam.github.io/webidl/#es-USVString
impl ToJSValConvertible for USVString {
    fn to_jsval(&self, cx: &mut JSContext, rval: MutableHandleValue) {
        self.0.to_jsval(cx, rval);
    }
}

/// Behavior for stringification of `JSVal`s.
#[derive(Clone, PartialEq)]
pub enum StringificationBehavior {
    /// Convert `null` to the string `"null"`.
    Default,
    /// Convert `null` to the empty string.
    Empty,
}

// SpiderMonkey's; the Boa version is in `mod strings` at the end of the file.
#[cfg(feature = "spidermonkey")]
// https://heycam.github.io/webidl/#es-DOMString
impl FromJSValConvertible for DOMString {
    type Config = StringificationBehavior;

    fn from_jsval(
        cx: &mut JSContext,
        value: HandleValue,
        null_behavior: StringificationBehavior,
    ) -> Result<ConversionResult<DOMString>, ()> {
        if null_behavior == StringificationBehavior::Empty && value.get().is_null() {
            Ok(ConversionResult::Success(DOMString::new()))
        } else {
            match DOMString::from_js_string(cx, value) {
                Ok(domstring) => Ok(ConversionResult::Success(domstring)),
                Err(_) => Err(()),
            }
        }
    }
}

// SpiderMonkey's; the Boa version is in `mod strings` at the end of the file.
#[cfg(feature = "spidermonkey")]
// http://heycam.github.io/webidl/#es-USVString
impl FromJSValConvertible for USVString {
    type Config = ();

    fn from_jsval(
        cx: &mut JSContext,
        value: HandleValue,
        _: (),
    ) -> Result<ConversionResult<USVString>, ()> {
        let Some(jsstr) = ptr::NonNull::new(unsafe { ToString(cx, value) }) else {
            debug!("ToString failed");
            return Err(());
        };

        // FIXME(ajeffrey): Convert directly from DOMString to USVString
        Ok(ConversionResult::Success(USVString(unsafe {
            jsstr_to_string(cx, jsstr)
        })))
    }
}

impl FromJSValConvertible for CodeUnits<Arc<[u16]>> {
    type Config = StringificationBehavior;

    /// <https://webidl.spec.whatwg.org/#js-DOMString>
    fn from_jsval(
        cx: &mut JSContext,
        value: HandleValue,
        null_behavior: StringificationBehavior,
    ) -> Result<ConversionResult<Self>, ()> {
        // Step 1: If V is null and the conversion is to an IDL type associated with the
        // [LegacyNullToEmptyString] extended attribute, then return the DOMString value that
        // represents the empty string.
        if null_behavior == StringificationBehavior::Empty && value.get().is_null() {
            return Ok(ConversionResult::Success(Self(Arc::default())));
        }
        // Step 2: Let x be ? ToString(V).
        rooted!(&in(cx) let mut string: *mut JSString);
        to_js_string(cx, value, &mut string.handle_mut()).map_err(|_| ())?;
        // Step 3: Return the IDL DOMString value that represents the same sequence of
        // code units as the one the JavaScript String value x represents.
        let string = BorrowedDOMString::from_js_string(string.handle());
        Ok(ConversionResult::Success(Self(string.to_code_units(cx))))
    }
}

impl<T: AsRef<[u16]>> ToJSValConvertible for CodeUnits<T> {
    /// <https://webidl.spec.whatwg.org/#js-DOMString>
    fn to_jsval(&self, cx: &mut JSContext, mut rval: MutableHandleValue) {
        // “the String value that represents the same sequence of code units that the IDL
        // DOMString represents.”
        let units = self.0.as_ref();
        let jsstr = unsafe { JS_NewUCStringCopyN(cx, units.as_ptr(), units.len()) };
        assert!(!jsstr.is_null());
        unsafe { rval.set(StringValue(&*jsstr)) };
    }
}

// SpiderMonkey's; the Boa version is in `mod strings` at the end of the file.
#[cfg(feature = "spidermonkey")]
// http://heycam.github.io/webidl/#es-ByteString
impl ToJSValConvertible for ByteString {
    fn to_jsval(&self, cx: &mut JSContext, mut rval: MutableHandleValue) {
        let jsstr = unsafe {
            JS_NewStringCopyN(
                cx,
                self.as_ptr() as *const libc::c_char,
                self.len() as libc::size_t,
            )
        };
        if jsstr.is_null() {
            panic!("JS_NewStringCopyN failed");
        }
        unsafe { rval.set(StringValue(&*jsstr)) };
    }
}

// SpiderMonkey's; the Boa version is in `mod strings` at the end of the file.
#[cfg(feature = "spidermonkey")]
// http://heycam.github.io/webidl/#es-ByteString
impl FromJSValConvertible for ByteString {
    type Config = ();

    fn from_jsval(
        cx: &mut JSContext,
        value: HandleValue,
        _option: (),
    ) -> Result<ConversionResult<ByteString>, ()> {
        unsafe {
            let string = ToString(cx, value);
            if string.is_null() {
                debug!("ToString failed");
                return Err(());
            }

            let latin1 = JS_DeprecatedStringHasLatin1Chars(string);
            if latin1 {
                let mut length = 0;
                let chars = JS_GetLatin1StringCharsAndLength(cx, string, &mut length);
                assert!(!chars.is_null());

                let char_slice = slice::from_raw_parts(chars as *mut u8, length);
                return Ok(ConversionResult::Success(ByteString::new(
                    char_slice.to_vec(),
                )));
            }

            let mut length = 0;
            let chars = JS_GetTwoByteStringCharsAndLength(cx, string, &mut length);
            let char_vec = slice::from_raw_parts(chars, length);

            if char_vec.iter().any(|&c| c > 0xFF) {
                throw_type_error(cx, c"Invalid ByteString");
                Err(())
            } else {
                Ok(ConversionResult::Success(ByteString::new(
                    char_vec.iter().map(|&c| c as u8).collect(),
                )))
            }
        }
    }
}

// On Boa this conversion is `js::dom`'s (`preck/js/src/boa/dom/conversions.rs`): the types and
// the trait are both foreign.
#[cfg(feature = "spidermonkey")]
impl<T> ToJSValConvertible for Reflector<T> {
    fn to_jsval(&self, cx: &mut JSContext, mut rval: MutableHandleValue) {
        let obj = self.get_jsobject().get();
        assert!(!obj.is_null());
        rval.set(ObjectValue(obj));
        maybe_wrap_value(cx, rval);
    }
}

// As above.
#[cfg(feature = "spidermonkey")]
impl<T: DomObject + IDLInterface> FromJSValConvertible for DomRoot<T> {
    type Config = ();

    fn from_jsval(
        cx: &mut JSContext,
        value: HandleValue,
        _config: Self::Config,
    ) -> Result<ConversionResult<DomRoot<T>>, ()> {
        Ok(match root_from_handlevalue(cx, value) {
            Ok(result) => ConversionResult::Success(result),
            Err(()) => ConversionResult::Failure(c"value is not an object".into()),
        })
    }
}

// As above.
#[cfg(feature = "spidermonkey")]
impl<T: DomObject> ToJSValConvertible for DomRoot<T> {
    fn to_jsval(&self, cx: &mut JSContext, rval: MutableHandleValue) {
        self.reflector().to_jsval(cx, rval);
    }
}

// As above.
#[cfg(feature = "spidermonkey")]
impl<T: DomObject> ToJSValConvertible for Dom<T> {
    fn to_jsval(&self, cx: &mut JSContext, rval: MutableHandleValue) {
        let root = self.as_rooted();
        root.to_jsval(cx, rval);
    }
}

// SpiderMonkey's: it reads the class of the object. Boa has none; it unwraps by prototype id (`root_from_handlevalue`).
#[cfg(feature = "spidermonkey")]
/// Get the `DOMClass` from `obj`, or `Err(())` if `obj` is not a DOM object.
///
/// # Safety
/// obj must point to a valid, non-null JS object.
#[allow(clippy::result_unit_err)]
pub unsafe fn get_dom_class(obj: *mut JSObject) -> Result<&'static DOMClass, ()> {
    unsafe {
        let clasp = get_object_class(obj);
        if is_dom_class(&*clasp) {
            trace!("plain old dom object");
            let domjsclass: *const DOMJSClass = clasp as *const DOMJSClass;
            return Ok(&(*domjsclass).dom_class);
        }
        if is_dom_proxy(obj) {
            trace!("proxy dom object");
            let dom_class: *const DOMClass = GetProxyHandlerExtra(obj) as *const DOMClass;
            if dom_class.is_null() {
                return Err(());
            }
            return Ok(&*dom_class);
        }
    }
    trace!("not a dom object");
    Err(())
}

// SpiderMonkey's: its proxy machinery (whether an object is a DOM proxy); Boa's is `js::dom::proxy` (issue 20).
#[cfg(feature = "spidermonkey")]
/// Returns whether `obj` is a DOM object implemented as a proxy.
///
/// # Safety
/// obj must point to a valid, non-null JS object.
pub unsafe fn is_dom_proxy(obj: *mut JSObject) -> bool {
    unsafe {
        let clasp = get_object_class(obj);
        ((*clasp).flags & js::JSCLASS_IS_PROXY) != 0 && IsProxyHandlerFamily(obj)
    }
}

/// The index of the slot wherein a pointer to the reflected DOM object is
/// stored for non-proxy bindings.
// We use slot 0 for holding the raw object.  This is safe for both
// globals and non-globals.
pub const DOM_OBJECT_SLOT: u32 = 0;

// SpiderMonkey's: it reads the class of the object. Boa has none; it unwraps by prototype id (`root_from_handlevalue`).
#[cfg(feature = "spidermonkey")]
/// Get the private pointer of a DOM object from a given reflector.
///
/// # Safety
/// obj must point to a valid non-null JS object.
pub unsafe fn private_from_object(obj: *mut JSObject) -> *const libc::c_void {
    let mut value = UndefinedValue();
    unsafe {
        if is_dom_object(obj) {
            JS_GetReservedSlot(obj, DOM_OBJECT_SLOT, &mut value);
        } else {
            debug_assert!(is_dom_proxy(obj));
            GetProxyReservedSlot(obj, 0, &mut value);
        };
    }
    if value.is_undefined() {
        ptr::null()
    } else {
        value.to_private()
    }
}

pub enum PrototypeCheck {
    Derive(fn(&'static DOMClass) -> bool),
    Depth { depth: usize, proto_id: u16 },
}

// SpiderMonkey's: it reads the class of the object. Boa has none; it unwraps by prototype id (`root_from_handlevalue`).
#[cfg(feature = "spidermonkey")]
/// Get a `*const libc::c_void` for the given DOM object, unwrapping any
/// wrapper around it first, and checking if the object is of the correct type.
///
/// Returns Err(()) if `obj` is an opaque security wrapper or if the object is
/// not an object for a DOM object of the given type (as defined by the
/// proto_id and proto_depth).
///
/// # Safety
/// obj must point to a valid, non-null JS object.
/// cx must point to a valid, non-null JS context.
#[inline]
#[allow(clippy::result_unit_err)]
pub unsafe fn private_from_proto_check(
    cx: &mut JSContext,
    mut obj: *mut JSObject,
    proto_check: PrototypeCheck,
) -> Result<*const libc::c_void, ()> {
    let dom_class = unsafe {
        get_dom_class(obj).or_else(|_| {
            if IsWrapper(obj) {
                trace!("found wrapper");
                obj = UnwrapObjectDynamic(obj, cx, /* stopAtWindowProxy = */ false);
                if obj.is_null() {
                    trace!("unwrapping security wrapper failed");
                    Err(())
                } else {
                    assert!(!IsWrapper(obj));
                    trace!("unwrapped successfully");
                    get_dom_class(obj)
                }
            } else {
                trace!("not a dom wrapper");
                Err(())
            }
        })?
    };

    let prototype_matches = match proto_check {
        PrototypeCheck::Derive(f) => (f)(dom_class),
        PrototypeCheck::Depth { depth, proto_id } => {
            dom_class.interface_chain[depth] as u16 == proto_id
        },
    };

    if prototype_matches {
        trace!("good prototype");
        Ok(unsafe { private_from_object(obj) })
    } else {
        trace!("bad prototype");
        Err(())
    }
}

// SpiderMonkey's: it reads the class of the object. Boa has none; it unwraps by prototype id (`root_from_handlevalue`).
#[cfg(feature = "spidermonkey")]
/// Get a `*const T` for a DOM object accessible from a `JSObject`.
///
/// # Safety
/// obj must point to a valid, non-null JS object.
/// cx must point to a valid, non-null JS context.
#[allow(clippy::result_unit_err)]
pub unsafe fn native_from_object<T>(cx: &mut JSContext, obj: *mut JSObject) -> Result<*const T, ()>
where
    T: DomObject + IDLInterface,
{
    unsafe {
        private_from_proto_check(cx, obj, PrototypeCheck::Derive(T::derives))
            .map(|ptr| ptr as *const T)
    }
}

// SpiderMonkey's: it reads the class of the object. Boa has none; it unwraps by prototype id (`root_from_handlevalue`).
#[cfg(feature = "spidermonkey")]
/// Get a `DomRoot<T>` for the given DOM object, unwrapping any wrapper
/// around it first, and checking if the object is of the correct type.
///
/// Returns Err(()) if `obj` is an opaque security wrapper or if the object is
/// not a reflector for a DOM object of the given type (as defined by the
/// proto_id and proto_depth).
///
/// # Safety
/// obj must point to a valid, non-null JS object.
/// cx must point to a valid, non-null JS context.
#[allow(clippy::result_unit_err)]
pub unsafe fn root_from_object<T>(cx: &mut JSContext, obj: *mut JSObject) -> Result<DomRoot<T>, ()>
where
    T: DomObject + IDLInterface,
{
    unsafe { native_from_object(cx, obj).map(|ptr| DomRoot::from_ref(&*ptr)) }
}

// SpiderMonkey's; the Boa version is at the end of the file.
#[cfg(feature = "spidermonkey")]
/// Get a `DomRoot<T>` for a DOM object accessible from a `HandleValue`.
/// Caller is responsible for throwing a JS exception if needed in case of error.
///
/// # Safety
/// cx must point to a valid, non-null JS context.
#[allow(clippy::result_unit_err)]
pub fn root_from_handlevalue<T>(cx: &mut JSContext, v: HandleValue) -> Result<DomRoot<T>, ()>
where
    T: DomObject + IDLInterface,
{
    if !v.get().is_object() {
        return Err(());
    }
    #[expect(unsafe_code)]
    unsafe {
        root_from_object(cx, v.get().to_object())
    }
}

/// Convert `id` to a `DOMString`. Returns `None` if `id` is not a string or
/// integer.
///
/// Handling of invalid UTF-16 in strings depends on the relevant option.
pub fn jsid_to_string(cx: &js::context::JSContext, id: HandleId) -> Option<DOMString> {
    let id_raw = *id;
    if id_raw.is_string() {
        let jsstr = id_raw.to_string();
        return Some(unsafe {
            // Safe as `to_string` should always point to a valid JSString.
            DOMString::from_raw_js_string(cx, jsstr).expect(
                "Should always be able to convert a property id that is a string to a DOMString",
            )
        });
    }

    if id_raw.is_int() {
        return Some(id_raw.to_int().to_string().into());
    }

    None
}

impl<T: Float + ToJSValConvertible> ToJSValConvertible for Finite<T> {
    #[inline]
    fn to_jsval(&self, cx: &mut JSContext, rval: MutableHandleValue) {
        let value = **self;
        value.to_jsval(cx, rval);
    }
}

impl<T: Float + FromJSValConvertible<Config = ()>> FromJSValConvertible for Finite<T> {
    type Config = ();

    fn from_jsval(
        cx: &mut JSContext,
        value: HandleValue,
        option: (),
    ) -> Result<ConversionResult<Finite<T>>, ()> {
        let result = match FromJSValConvertible::from_jsval(cx, value, option)? {
            ConversionResult::Success(v) => v,
            ConversionResult::Failure(error) => {
                // FIXME(emilio): Why throwing instead of propagating the error?
                throw_type_error(cx, &error);
                return Err(());
            },
        };
        match Finite::new(result) {
            Some(v) => Ok(ConversionResult::Success(v)),
            None => {
                throw_type_error(cx, c"this argument is not a finite floating-point value");
                Err(())
            },
        }
    }
}

// SpiderMonkey's: it reads the class of the object. Boa has none; it unwraps by prototype id (`root_from_handlevalue`).
#[cfg(feature = "spidermonkey")]
/// Get a `*const libc::c_void` for the given DOM object, unless it is a DOM
/// wrapper, and checking if the object is of the correct type.
///
/// Returns Err(()) if `obj` is a wrapper or if the object is not an object
/// for a DOM object of the given type (as defined by the proto_id and proto_depth).
#[inline]
#[allow(clippy::result_unit_err)]
unsafe fn private_from_proto_check_static(
    obj: *mut JSObject,
    proto_check: fn(&'static DOMClass) -> bool,
) -> Result<*const libc::c_void, ()> {
    unsafe {
        let dom_class = get_dom_class(obj).map_err(|_| ())?;
        if proto_check(dom_class) {
            trace!("good prototype");
            Ok(private_from_object(obj))
        } else {
            trace!("bad prototype");
            Err(())
        }
    }
}

// SpiderMonkey's: it reads the class of the object. Boa has none; it unwraps by prototype id (`root_from_handlevalue`).
#[cfg(feature = "spidermonkey")]
/// Get a `*const T` for a DOM object accessible from a `JSObject`, where the DOM object
/// is guaranteed not to be a wrapper.
///
/// # Safety
/// `obj` must point to a valid, non-null JSObject.
#[allow(clippy::result_unit_err)]
pub unsafe fn native_from_object_static<T>(obj: *mut JSObject) -> Result<*const T, ()>
where
    T: DomObject + IDLInterface,
{
    unsafe { private_from_proto_check_static(obj, T::derives).map(|ptr| ptr as *const T) }
}

// SpiderMonkey's: it reads the class of the object. Boa has none; it unwraps by prototype id (`root_from_handlevalue`).
#[cfg(feature = "spidermonkey")]
/// Get a `*const T` for a DOM object accessible from a `HandleValue`.
/// Caller is responsible for throwing a JS exception if needed in case of error.
///
/// # Safety
/// `cx` must point to a valid, non-null JSContext.
#[allow(clippy::result_unit_err)]
pub fn native_from_handlevalue<T>(cx: &mut JSContext, v: HandleValue) -> Result<*const T, ()>
where
    T: DomObject + IDLInterface,
{
    if !v.get().is_object() {
        return Err(());
    }

    #[expect(unsafe_code)]
    unsafe {
        native_from_object(cx, v.get().to_object())
    }
}

impl<T: ToJSValConvertible + JSTraceable> ToJSValConvertible for RootedTraceableBox<T> {
    #[inline]
    fn to_jsval(&self, cx: &mut JSContext, rval: MutableHandleValue) {
        let value = &**self;
        value.to_jsval(cx, rval);
    }
}

impl<T> FromJSValConvertible for RootedTraceableBox<Heap<T>>
where
    T: FromJSValConvertible + js::rust::GCMethods + Copy,
    Heap<T>: JSTraceable + Default,
{
    type Config = T::Config;

    fn from_jsval(
        cx: &mut JSContext,
        value: HandleValue,
        config: Self::Config,
    ) -> Result<ConversionResult<Self>, ()> {
        T::from_jsval(cx, value, config).map(|result| match result {
            ConversionResult::Success(inner) => {
                ConversionResult::Success(RootedTraceableBox::from_box(Heap::boxed(inner)))
            },
            ConversionResult::Failure(msg) => ConversionResult::Failure(msg),
        })
    }
}

// SpiderMonkey's, which reads the class of the object; the Boa version is at the end of the file.
#[cfg(feature = "spidermonkey")]
/// Returns whether `value` is an array-like object (Array, FileList,
/// HTMLCollection, HTMLFormControlsCollection, HTMLOptionsCollection,
/// NodeList, DOMTokenList).
pub fn is_array_like<D: crate::DomTypes>(cx: &mut JSContext, value: HandleValue) -> bool {
    let mut is_array = false;
    assert!(unsafe { IsArrayObject(cx, value, &mut is_array) });
    if is_array {
        return true;
    }

    let object: *mut JSObject = match FromJSValConvertible::from_jsval(cx, value, ()).unwrap() {
        ConversionResult::Success(object) => object,
        _ => return false,
    };

    unsafe {
        // TODO: HTMLAllCollection
        if root_from_object::<D::DOMTokenList>(cx, object).is_ok() {
            return true;
        }
        if root_from_object::<D::FileList>(cx, object).is_ok() {
            return true;
        }
        if root_from_object::<D::HTMLCollection>(cx, object).is_ok() {
            return true;
        }
        if root_from_object::<D::HTMLFormControlsCollection>(cx, object).is_ok() {
            return true;
        }
        if root_from_object::<D::HTMLOptionsCollection>(cx, object).is_ok() {
            return true;
        }
        if root_from_object::<D::NodeList>(cx, object).is_ok() {
            return true;
        }
    }

    false
}

#[cfg(not(feature = "spidermonkey"))]
/// Get the `WindowProxy` that a `HandleValue` is, as SpiderMonkey's below. No realm is asked, as its
/// `IsWindowProxy` asks none: the caller gets which browsing context it is and nothing of its window.
/// Caller is responsible for throwing a JS exception if needed in case of error.
pub(crate) unsafe fn windowproxy_from_handlevalue<D: crate::DomTypes>(
    v: HandleValue,
) -> Result<DomRoot<D::WindowProxy>, ()> {
    if !v.get().is_object() {
        return Err(());
    }
    <D as crate::interfaces::DomHelpers<D>>::window_proxy_of_object(v.get().to_object()).ok_or(())
}

#[cfg(feature = "spidermonkey")]
/// Get a `DomRoot<T>` for a WindowProxy accessible from a `HandleValue`.
/// Caller is responsible for throwing a JS exception if needed in case of error.
pub(crate) unsafe fn windowproxy_from_handlevalue<D: crate::DomTypes>(
    v: HandleValue,
) -> Result<DomRoot<D::WindowProxy>, ()> {
    if !v.get().is_object() {
        return Err(());
    }
    let object = v.get().to_object();
    unsafe {
        if !IsWindowProxy(object) {
            return Err(());
        }
        let mut value = UndefinedValue();
        GetProxyReservedSlot(object, 0, &mut value);
        let ptr = value.to_private() as *const D::WindowProxy;
        Ok(DomRoot::from_ref(&*ptr))
    }
}

#[allow(deprecated)]
impl<D: crate::DomTypes> EventModifierInit<D> {
    pub fn modifiers(&self) -> Modifiers {
        let mut modifiers = Modifiers::empty();
        if self.altKey {
            modifiers.insert(Modifiers::ALT);
        }
        if self.ctrlKey {
            modifiers.insert(Modifiers::CONTROL);
        }
        if self.shiftKey {
            modifiers.insert(Modifiers::SHIFT);
        }
        if self.metaKey {
            modifiers.insert(Modifiers::META);
        }
        if self.keyModifierStateAltGraph {
            modifiers.insert(Modifiers::ALT_GRAPH);
        }
        if self.keyModifierStateCapsLock {
            modifiers.insert(Modifiers::CAPS_LOCK);
        }
        if self.keyModifierStateFn {
            modifiers.insert(Modifiers::FN);
        }
        if self.keyModifierStateFnLock {
            modifiers.insert(Modifiers::FN_LOCK);
        }
        if self.keyModifierStateHyper {
            modifiers.insert(Modifiers::HYPER);
        }
        if self.keyModifierStateNumLock {
            modifiers.insert(Modifiers::NUM_LOCK);
        }
        if self.keyModifierStateScrollLock {
            modifiers.insert(Modifiers::SCROLL_LOCK);
        }
        if self.keyModifierStateSuper {
            modifiers.insert(Modifiers::SUPER);
        }
        if self.keyModifierStateSymbol {
            modifiers.insert(Modifiers::SYMBOL);
        }
        if self.keyModifierStateSymbolLock {
            modifiers.insert(Modifiers::SYMBOL_LOCK);
        }
        modifiers
    }
}

/// Get a property from a JS object.
pub fn get_property_jsval(
    cx: &mut JSContext,
    object: HandleObject,
    name: &ffi::CStr,
    rval: MutableHandleValue,
) -> Fallible<()> {
    if !JS_GetProperty(cx, object, name, rval) {
        return Err(Error::JSFailed);
    }

    Ok(())
}

/// Get a property from a JS object, and convert it to a Rust value.
pub fn get_property<T>(
    cx: &mut JSContext,
    object: HandleObject,
    name: &ffi::CStr,
    option: T::Config,
) -> Fallible<Option<T>>
where
    T: FromJSValConvertible,
{
    rooted!(&in(cx) let mut result = UndefinedValue());
    get_property_jsval(cx, object, name, result.handle_mut())?;

    if result.is_undefined() {
        return Ok(None);
    }

    let value = T::from_jsval(cx, result.handle(), option);
    match value {
        Ok(ConversionResult::Success(value)) => Ok(Some(value)),
        Ok(ConversionResult::Failure(error)) => Err(Error::Type(error.into_owned())),
        Err(()) => Err(Error::JSFailed),
    }
}

// The conversions of the strings and of the handles of DOM objects on Boa (milestone 3, issue 9 of
// `docs/design/boa-swap/milestone-3.md`): what the SpiderMonkey ones above are, over the stand-in's names for
// the same functions of `mozjs` (`js::rust::ToString`, `js::conversions::jsstr_to_string`). A string of the
// engine is read as a Rust string, which is what `DOMString::from_js_string` does here too (`domstring.rs`):
// the `DOMString` that holds a `JSString` is the one that SpiderMonkey makes to avoid the copy of a Latin-1
// string, and Boa's strings are not read in place yet. (The conversions of the handles of DOM objects to and from
// a value are `js::dom`'s: the types are not this crate's.)
#[cfg(not(feature = "spidermonkey"))]
mod strings {
    use js::conversions::jsstr_to_string;
    use js::rust::ToString;

    use super::*;

    // https://heycam.github.io/webidl/#es-DOMString
    impl FromJSValConvertible for DOMString {
        type Config = StringificationBehavior;

        fn from_jsval(
            cx: &mut JSContext,
            value: HandleValue,
            null_behavior: StringificationBehavior,
        ) -> Result<ConversionResult<DOMString>, ()> {
            if null_behavior == StringificationBehavior::Empty && value.get().is_null() {
                Ok(ConversionResult::Success(DOMString::new()))
            } else {
                match DOMString::from_js_string(cx, value) {
                    Ok(domstring) => Ok(ConversionResult::Success(domstring)),
                    Err(_) => Err(()),
                }
            }
        }
    }

    // http://heycam.github.io/webidl/#es-USVString
    impl FromJSValConvertible for USVString {
        type Config = ();

        fn from_jsval(
            cx: &mut JSContext,
            value: HandleValue,
            _: (),
        ) -> Result<ConversionResult<USVString>, ()> {
            let Some(jsstr) = ptr::NonNull::new(unsafe { ToString(cx, value) }) else {
                debug!("ToString failed");
                return Err(());
            };
            // The string of the engine holds UTF-16 code units, and a lone surrogate in it becomes U+FFFD
            // in the Rust string, which is what a `USVString` is.
            Ok(ConversionResult::Success(USVString(unsafe {
                jsstr_to_string(cx, jsstr)
            })))
        }
    }

    // http://heycam.github.io/webidl/#es-ByteString
    impl ToJSValConvertible for ByteString {
        fn to_jsval(&self, cx: &mut JSContext, rval: MutableHandleValue) {
            // Each byte is one code unit of Latin-1.
            let string: String = self.iter().map(|&byte| char::from(byte)).collect();
            string.to_jsval(cx, rval);
        }
    }

    // http://heycam.github.io/webidl/#es-ByteString
    impl FromJSValConvertible for ByteString {
        type Config = ();

        fn from_jsval(
            cx: &mut JSContext,
            value: HandleValue,
            _option: (),
        ) -> Result<ConversionResult<ByteString>, ()> {
            let Some(jsstr) = ptr::NonNull::new(unsafe { ToString(cx, value) }) else {
                debug!("ToString failed");
                return Err(());
            };
            // A code unit above 0xFF is not a byte. A lone surrogate is U+FFFD in the Rust string, which is
            // above 0xFF as well, so it is refused as it is on SpiderMonkey.
            let string = unsafe { jsstr_to_string(cx, jsstr) };
            if string.chars().any(|c| u32::from(c) > 0xFF) {
                throw_type_error(cx, c"Invalid ByteString");
                Err(())
            } else {
                Ok(ConversionResult::Success(ByteString::new(
                    string.chars().map(|c| c as u8).collect(),
                )))
            }
        }
    }
}

/// Get a `DomRoot<T>` for a DOM object accessible from a `HandleValue`: the DOM object that the wrapper stands
/// for, if the value is a wrapper whose prototype id says that it is a `T` or derived from one. A window proxy
/// whose window the current realm may not reach is none, and no exception is left pending.
/// Caller is responsible for throwing a JS exception if needed in case of error.
#[cfg(not(feature = "spidermonkey"))]
#[allow(clippy::result_unit_err)]
pub fn root_from_handlevalue<T>(cx: &mut JSContext, v: HandleValue) -> Result<DomRoot<T>, ()>
where
    T: js::dom::DomObject,
{
    let value = js::dom::interface::value_of(v);
    value
        .as_object()
        .and_then(|object| js::dom::unwrap_dom_of_script::<T>(cx, &object))
        .ok_or(())
}

/// Get a `*const T` for a DOM object accessible from a `HandleValue`, as [`root_from_handlevalue`] finds it.
/// The pointer is good for as long as the wrapper is alive: the generated code makes a handle of it at once
/// (`Dom::from_ref`, for an item of a variadic argument of an interface type), while the arguments hold the
/// wrapper. Caller is responsible for throwing a JS exception if needed in case of error.
#[cfg(not(feature = "spidermonkey"))]
#[allow(clippy::result_unit_err)]
pub fn native_from_handlevalue<T>(cx: &mut JSContext, v: HandleValue) -> Result<*const T, ()>
where
    T: js::dom::DomObject,
{
    root_from_handlevalue::<T>(cx, v).map(|root| &*root as *const T)
}

/// Returns whether `value` is an array-like object (Array, FileList,
/// HTMLCollection, HTMLFormControlsCollection, HTMLOptionsCollection,
/// NodeList, DOMTokenList): an array, or the wrapper of one of those interfaces, which its prototype id says.
/// A value that is not an object is not one.
#[cfg(not(feature = "spidermonkey"))]
pub fn is_array_like<D: crate::DomTypes>(cx: &mut JSContext, value: HandleValue) -> bool {
    let mut is_array = false;
    assert!(unsafe { IsArrayObject(cx, value, &mut is_array) });
    if is_array {
        return true;
    }

    // TODO: HTMLAllCollection
    root_from_handlevalue::<D::DOMTokenList>(cx, value).is_ok() ||
        root_from_handlevalue::<D::FileList>(cx, value).is_ok() ||
        root_from_handlevalue::<D::HTMLCollection>(cx, value).is_ok() ||
        root_from_handlevalue::<D::HTMLFormControlsCollection>(cx, value).is_ok() ||
        root_from_handlevalue::<D::HTMLOptionsCollection>(cx, value).is_ok() ||
        root_from_handlevalue::<D::NodeList>(cx, value).is_ok()
}

// The functions above that read the class of an object, on Boa (issue 9 of milestone 4,
// `docs/design/boa-swap/milestone-4.md`). A Boa object has no class: the wrapper of a DOM object is an object
// whose data holds the DOM object (`js::dom`), or the target of the proxy that stands in front of it (an interface
// with indexed or named properties), and what it is, is the prototype id of the DOM object's reflector. So each
// function asks `js::dom` for the wrapper's data instead, with no class, and `*mut JSObject` is the object's own
// address, as everywhere in the stand-in.
#[cfg(not(feature = "spidermonkey"))]
mod objects {
    use std::ptr::{self, NonNull};

    use js::dom::interface::JsObject;
    use js::dom::proxy::proxy_target;
    use js::dom::{
        DomObject as EngineDomObject, Reflector, is_window_proxy, unwrap_dom, unwrap_dom_of_script,
    };
    use js::interop::pointer_to_object;

    use super::*;

    /// The object that `obj` points at.
    ///
    /// # Safety
    /// `obj` must point to a valid, non-null object, which the caller keeps alive until the call returns.
    unsafe fn object_at(obj: *mut JSObject) -> Option<JsObject> {
        // SAFETY: as for the caller.
        NonNull::new(obj).map(|obj| unsafe { pointer_to_object(obj) })
    }

    /// The DOM object that `object` is the wrapper of, or the proxy in front of the wrapper of, as the start of
    /// every DOM object (a reflector), whatever its interface is. It asks no realm, so it is for what reads the
    /// interface or the address only (`private_from_object`, `get_dom_class`), never for the conversion of a
    /// value that script gave, which `unwrap_dom_of_script` is for.
    fn dom_object_of(object: &JsObject) -> Option<DomRoot<Reflector<()>>> {
        unwrap_dom::<Reflector<()>>(object)
    }

    /// Returns whether `obj` is a DOM object implemented as a proxy: the proxy that an interface with indexed or
    /// named properties puts in front of its wrapper.
    ///
    /// # Safety
    /// obj must point to a valid, non-null JS object.
    pub unsafe fn is_dom_proxy(obj: *mut JSObject) -> bool {
        // SAFETY: as for the caller.
        unsafe { object_at(obj) }.is_some_and(|object| proxy_target(&object).is_some())
    }

    /// Get the private pointer of a DOM object from a given reflector: the address of the DOM object, or null if
    /// `obj` is not a wrapper of one.
    ///
    /// # Safety
    /// obj must point to a valid non-null JS object. The pointer is good for as long as the wrapper is alive.
    pub unsafe fn private_from_object(obj: *mut JSObject) -> *const libc::c_void {
        // SAFETY: as for the caller.
        let Some(object) = (unsafe { object_at(obj) }) else {
            return ptr::null();
        };
        // The reflector is at offset 0 of every DOM object (`js::dom::DomObject`), so its address is the DOM
        // object's. Only the address is used.
        dom_object_of(&object).map_or(ptr::null(), |root| {
            &*root as *const Reflector<()> as *const libc::c_void
        })
    }

    /// Get a `*const T` for a DOM object accessible from a `JSObject`, where the DOM object is guaranteed not to
    /// be a wrapper (there are no wrappers of another compartment on Boa, so this is every object).
    ///
    /// Returns Err(()) if `obj` is not a wrapper of a DOM object that is a `T` or derived from one, by its
    /// prototype id. The pointer is good for as long as the wrapper is alive.
    /// A window proxy is none: there is no context to ask which realm follows it (SpiderMonkey's static unwrap
    /// refuses a wrapper too).
    ///
    /// # Safety
    /// `obj` must point to a valid, non-null JSObject.
    #[allow(clippy::result_unit_err)]
    pub unsafe fn native_from_object_static<T>(obj: *mut JSObject) -> Result<*const T, ()>
    where
        T: DomObject + IDLInterface + EngineDomObject,
    {
        // SAFETY: as for the caller.
        let object = unsafe { object_at(obj) }.ok_or(())?;
        if is_window_proxy(obj) {
            return Err(());
        }
        let root = unwrap_dom::<T>(&object).ok_or(())?;
        Ok(&*root as *const T)
    }

    /// Get a `*const T` for a DOM object accessible from a `JSObject`. A window proxy is followed only if the
    /// current realm may reach its window.
    ///
    /// # Safety
    /// obj must point to a valid, non-null JS object.
    /// cx must point to a valid, non-null JS context.
    #[allow(clippy::result_unit_err)]
    pub unsafe fn native_from_object<T>(
        cx: &mut JSContext,
        obj: *mut JSObject,
    ) -> Result<*const T, ()>
    where
        T: DomObject + IDLInterface + EngineDomObject,
    {
        // SAFETY: as for the caller.
        let object = unsafe { object_at(obj) }.ok_or(())?;
        let root = unwrap_dom_of_script::<T>(cx, &object).ok_or(())?;
        Ok(&*root as *const T)
    }

    /// Get a `DomRoot<T>` for the given DOM object, checking if the object is of the correct type.
    ///
    /// Returns Err(()) if `obj` is not a wrapper of a DOM object that is a `T` or derived from one.
    ///
    /// # Safety
    /// obj must point to a valid, non-null JS object.
    /// cx must point to a valid, non-null JS context.
    #[allow(clippy::result_unit_err)]
    pub unsafe fn root_from_object<T>(
        cx: &mut JSContext,
        obj: *mut JSObject,
    ) -> Result<DomRoot<T>, ()>
    where
        T: DomObject + IDLInterface + EngineDomObject,
    {
        // SAFETY: as for the caller.
        let object = unsafe { object_at(obj) }.ok_or(())?;
        unwrap_dom_of_script::<T>(cx, &object).ok_or(())
    }

    /// What `get_dom_class` finds on Boa. SpiderMonkey's `DOMClass` is a table in the class of an object, with
    /// `malloc_size_of` and the type id; Boa has no class, and a wrapper says only which interface it is of, by
    /// the prototype id of its reflector. The chain is that interface and the ones it derives from, root first
    /// (`PrototypeList::ANCESTORS`); the type id of an interface is `type_id()` of the generated code, and the
    /// size of the DOM object is the collector's.
    #[derive(Clone, Copy, Debug)]
    pub struct WrapperClass {
        /// The interface of the DOM object.
        pub interface: PrototypeList::ID,
        /// The interface and the ones it derives from, root first: `interface` is the last.
        pub interface_chain: &'static [PrototypeList::ID],
    }

    /// Get the interface of `obj`, or `Err(())` if `obj` is not a wrapper of a DOM object (or the proxy in front
    /// of one).
    ///
    /// # Safety
    /// obj must point to a valid, non-null JS object.
    #[allow(clippy::result_unit_err)]
    pub unsafe fn get_dom_class(obj: *mut JSObject) -> Result<WrapperClass, ()> {
        // SAFETY: as for the caller.
        let object = unsafe { object_at(obj) }.ok_or(())?;
        let root = dom_object_of(&object).ok_or(())?;
        let id = root.proto_id();
        Ok(WrapperClass {
            interface: PrototypeList::proto_id_to_id(id),
            interface_chain: PrototypeList::ancestors(id),
        })
    }
}
#[cfg(not(feature = "spidermonkey"))]
pub use self::objects::*;
