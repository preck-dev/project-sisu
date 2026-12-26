/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

#![cfg_attr(crown, allow(crown::jscontext_first_arg))]

use std::ffi::CStr;
use std::os::raw::{c_char, c_void};
use std::ptr::{self, NonNull};
use std::slice;

// SpiderMonkey's, for `generic_call` (below).
#[cfg(feature = "spidermonkey")]
use js::JS_CALLEE;
use js::context::{JSContext, RawJSContext};
use js::conversions::ToJSValConvertible;
use js::gc::Handle;
// SpiderMonkey's: it reads the table of prototypes from a reserved slot of the global (see `DOM_PROTOTYPE_SLOT`).
#[cfg(feature = "spidermonkey")]
use js::glue::JS_GetReservedSlot;
#[cfg(feature = "spidermonkey")]
use js::glue::RUST_FUNCTION_VALUE_TO_JITINFO;
#[cfg(feature = "spidermonkey")]
use js::jsapi::{
    AtomToLinearString, CallArgs, GetLinearStringCharAt, GetLinearStringLength,
    GetNonCCWObjectGlobal, JSAtom, JSJitInfo, StringIsArrayIndex, jsid,
};
// SpiderMonkey's: what its `exception_to_promise` uses (below); Boa's is in `boa/utils.rs`.
#[cfg(feature = "spidermonkey")]
use js::jsapi::{ExceptionStackBehavior, MutableHandleValue as RawMutableHandleValue};
// SpiderMonkey's: the lazy hooks of a global (see `enumerate_global`).
#[cfg(feature = "spidermonkey")]
use js::jsapi::{
    HandleId as RawHandleId, HandleObject as RawHandleObject, JS_DeprecatedStringHasLatin1Chars,
    JS_GetLatin1StringCharsAndLength, JS_IsGlobalObject, JS_MayResolveStandardClass,
    JS_NewEnumerateStandardClasses, JS_ResolveStandardClass, JSAtomState,
    MutableHandleIdVector as RawMutableHandleIdVector, PropertyKey,
};
use js::jsapi::{Heap, JSObject, JSTracer};
// SpiderMonkey's: the lazy hooks of a global (see `enumerate_global`).
#[cfg(feature = "spidermonkey")]
use js::jsid::StringId;
use js::jsval::{JSVal, UndefinedValue};
use js::rooted;
// SpiderMonkey's: its proxy machinery (a `jsid` that is an array index); Boa's is `js::dom::proxy` (issue 20).
#[cfg(feature = "spidermonkey")]
use js::rust::HandleId;
// SpiderMonkey's: it reads the class of the global (see `get_proto_or_iface_array`).
#[cfg(feature = "spidermonkey")]
use js::rust::get_object_class;
// SpiderMonkey's: the lazy hooks of a global, and its `JSJitInfo` calls (see `generic_method`).
#[cfg(feature = "spidermonkey")]
use js::rust::wrappers2::{
    AppendToIdVector, CallJitGetterOp, CallJitMethodOp, CallJitSetterOp, JS_AtomizeStringN,
};
// SpiderMonkey's: what its `exception_to_promise` uses (below); Boa's is in `boa/utils.rs`.
#[cfg(feature = "spidermonkey")]
use js::rust::wrappers2::{CallOriginalPromiseReject, JS_GetPendingException};
use js::rust::wrappers2::{
    JS_ClearPendingException, JS_FreezeObject, JS_HasOwnProperty, JS_SetProperty,
};
// SpiderMonkey's: its proxy machinery (the property of an object by `jsid`); Boa's is `js::dom::proxy` (issue 20).
#[cfg(feature = "spidermonkey")]
use js::rust::wrappers2::{JS_ForwardGetPropertyTo, JS_HasPropertyById};
use js::rust::{HandleObject, HandleValue, MutableHandleValue, Runtime};
use malloc_size_of::MallocSizeOfOps;

use crate::DomTypes;
use crate::codegen::Globals::Globals;
use crate::codegen::InheritTypes::TopTypeId;
use crate::codegen::PrototypeList::{self, MAX_PROTO_CHAIN_LENGTH, PROTO_OR_IFACE_LENGTH};
use crate::conversions::PrototypeCheck;
// SpiderMonkey's, for `generic_call`, as the checks of origin below.
#[cfg(feature = "spidermonkey")]
use crate::conversions::private_from_proto_check;
use crate::error::throw_invalid_this;
use crate::interfaces::DomHelpers;
// SpiderMonkey's: the import of `define_dictionary_property` below, whose only callers are in `dom/indexeddb/key.rs` in `script`, which is milestone 4's.
#[cfg(feature = "spidermonkey")]
use crate::js::JS_DefineProperty;
// SpiderMonkey's: its proxy machinery (the prototype of an object); Boa's is `js::dom::proxy` (issue 20).
#[cfg(feature = "spidermonkey")]
use crate::js::JS_GetPrototype;
// SpiderMonkey's: what its `exception_to_promise` uses (below); Boa's is in `boa/utils.rs`.
#[cfg(feature = "spidermonkey")]
use crate::js::JS_SetPendingException;
use crate::js::{JS_GetProperty, JS_IsExceptionPending, PropertyFlags};
#[cfg(feature = "spidermonkey")]
use crate::proxyhandler::{
    is_cross_origin_object, is_platform_object_same_origin, report_cross_origin_denial,
};
use crate::str::DOMString;
// SpiderMonkey's: it traces the table of prototypes of a global (see `trace_global`).
#[cfg(feature = "spidermonkey")]
use crate::trace::trace_object;

// The generic accessors of the generated glue, written fresh over `js::dom::interface` (milestone 3, issue 9).
#[cfg(not(feature = "spidermonkey"))]
#[path = "boa/utils.rs"]
mod boa;
#[cfg(not(feature = "spidermonkey"))]
pub use self::boa::*;

/// The struct that holds inheritance information for DOM object reflectors.
#[derive(Clone, Copy)]
pub struct DOMClass {
    /// A list of interfaces that this object implements, in order of decreasing
    /// derivedness.
    pub interface_chain: [PrototypeList::ID; MAX_PROTO_CHAIN_LENGTH],

    /// The last valid index of `interface_chain`.
    pub depth: u8,

    /// The type ID of that interface.
    pub type_id: TopTypeId,

    /// The MallocSizeOf function wrapper for that interface.
    pub malloc_size_of: unsafe fn(ops: &mut MallocSizeOfOps, *const c_void) -> usize,

    /// The `Globals` flag for this global interface, if any.
    pub global: Globals,

    /// Creates a type-erased weak reference to an instance of this interface,
    /// or `None` if the interface is not weak referenceable.
    ///
    /// The pointer must point to a live instance of this interface, which
    /// is owned by an `Rc` of this interface (see `downgrade_erased`).
    pub downgrade_weak: Option<DowngradeWeakFn>,

    /// `[LegacyOverrideBuiltIns]`: a named property hides the members of the prototype chain.
    pub override_builtins: bool,
}
unsafe impl Sync for DOMClass {}

pub type DowngradeWeakFn = unsafe fn(*const c_void) -> std::rc::Weak<dyn std::any::Any>;

// SpiderMonkey's: the `JSClass` of a DOM object's reflector. A Boa object has no class; `js::dom` finds the type of a wrapper by its prototype id.
#[cfg(feature = "spidermonkey")]
/// The JSClass used for DOM object reflectors.
#[derive(Copy)]
#[repr(C)]
pub struct DOMJSClass {
    /// The actual JSClass.
    pub base: js::jsapi::JSClass,
    /// Associated data for DOM object reflectors.
    pub dom_class: DOMClass,
}
// SpiderMonkey's, with `DOMJSClass` above.
#[cfg(feature = "spidermonkey")]
impl Clone for DOMJSClass {
    fn clone(&self) -> DOMJSClass {
        *self
    }
}
// SpiderMonkey's, with `DOMJSClass` above.
#[cfg(feature = "spidermonkey")]
unsafe impl Sync for DOMJSClass {}

/// The index of the slot where the object holder of that interface's
/// unforgeable members are defined.
pub(crate) const DOM_PROTO_UNFORGEABLE_HOLDER_SLOT: u32 = 0;

// SpiderMonkey's: the table of prototypes that it keeps in a reserved slot of a global. On Boa the world holds them (`set_world_prototype`, issue 10).
#[cfg(feature = "spidermonkey")]
/// The index of the slot that contains a reference to the ProtoOrIfaceArray.
// All DOM globals must have a slot at DOM_PROTOTYPE_SLOT.
pub(crate) const DOM_PROTOTYPE_SLOT: u32 = js::JSCLASS_GLOBAL_SLOT_COUNT;

// SpiderMonkey's: the flag of its global's class. The role that it plays on Boa is `install_world`'s, which `create_global_object` makes the global's realm a world with.
#[cfg(feature = "spidermonkey")]
/// The flag set on the `JSClass`es for DOM global objects.
// NOTE: This is baked into the Ion JIT as 0 in codegen for LGetDOMProperty and
// LSetDOMProperty. Those constants need to be changed accordingly if this value
// changes.
pub(crate) const JSCLASS_DOM_GLOBAL: u32 = js::JSCLASS_USERBIT1;

// SpiderMonkey's: the table of prototypes that it keeps in a reserved slot of a global. On Boa the world holds them (`set_world_prototype`, issue 10).
#[cfg(feature = "spidermonkey")]
/// Returns the ProtoOrIfaceArray for the given global object.
/// Fails if `global` is not a DOM global object.
///
/// # Safety
/// `global` must point to a valid, non-null JS object.
pub(crate) unsafe fn get_proto_or_iface_array(global: *mut JSObject) -> *mut ProtoOrIfaceArray {
    unsafe {
        assert_ne!(((*get_object_class(global)).flags & JSCLASS_DOM_GLOBAL), 0);
        let mut slot = UndefinedValue();
        JS_GetReservedSlot(global, DOM_PROTOTYPE_SLOT, &mut slot);
        slot.to_private() as *mut ProtoOrIfaceArray
    }
}

/// An array of *mut JSObject of size PROTO_OR_IFACE_LENGTH.
pub type ProtoOrIfaceArray = [*mut JSObject; PROTO_OR_IFACE_LENGTH];

// SpiderMonkey's: its proxy machinery (a property of the prototype of a proxy); Boa's is `js::dom::proxy` (issue 20).
#[cfg(feature = "spidermonkey")]
/// Gets the property `id` on  `proxy`'s prototype. If it exists, `*found` is
/// set to true and `*vp` to the value, otherwise `*found` is set to false.
///
/// Returns false on JSAPI failure.
pub(crate) fn get_property_on_prototype(
    cx: &mut JSContext,
    proxy: HandleObject,
    receiver: HandleValue,
    id: HandleId,
    found: &mut bool,
    vp: MutableHandleValue,
) -> bool {
    rooted!(&in(cx) let mut proto = ptr::null_mut::<JSObject>());
    if !JS_GetPrototype(cx, proxy, proto.handle_mut()) || proto.is_null() {
        *found = false;
        return true;
    }
    let mut has_property = false;
    if unsafe { !JS_HasPropertyById(cx, proto.handle(), id, &mut has_property) } {
        return false;
    }
    *found = has_property;
    if !has_property {
        return true;
    }

    unsafe { JS_ForwardGetPropertyTo(cx, proto.handle(), id, receiver, vp) }
}

// SpiderMonkey's: its proxy machinery (a `jsid` that is an array index); Boa's is `js::dom::proxy` (issue 20).
#[cfg(feature = "spidermonkey")]
/// Get an array index from the given `jsid`. Returns `None` if the given
/// `jsid` is not an integer.
pub fn get_array_index_from_id(id: HandleId) -> Option<u32> {
    let raw_id = *id;
    if raw_id.is_int() {
        return Some(raw_id.to_int() as u32);
    }

    if raw_id.is_void() || !raw_id.is_string() {
        return None;
    }

    unsafe {
        let atom = raw_id.to_string() as *mut JSAtom;
        let s = AtomToLinearString(atom);
        if GetLinearStringLength(s) == 0 {
            return None;
        }

        let chars = [GetLinearStringCharAt(s, 0)];
        let first_char = char::decode_utf16(chars.iter().cloned())
            .next()
            .map_or('\0', |r| r.unwrap_or('\0'));
        if first_char.is_ascii_lowercase() {
            return None;
        }

        let mut i = 0;
        if StringIsArrayIndex(s, &mut i) {
            Some(i)
        } else {
            None
        }
    }

    /*let s = jsstr_to_string(cx, RUST_JSID_TO_STRING(raw_id));
    if s.len() == 0 {
        return None;
    }

    let first = s.chars().next().unwrap();
    if first.is_ascii_lowercase() {
        return None;
    }

    let mut i: u32 = 0;
    let is_array = if s.is_ascii() {
        let chars = s.as_bytes();
        StringIsArrayIndex1(chars.as_ptr() as *const _, chars.len() as u32, &mut i)
    } else {
        let chars = s.encode_utf16().collect::<Vec<u16>>();
        let slice = chars.as_slice();
        StringIsArrayIndex2(slice.as_ptr(), chars.len() as u32, &mut i)
    };

    if is_array {
        Some(i)
    } else {
        None
    }*/
}

/// Find the enum equivelent of a string given by `v` in `pairs`.
/// Returns `Err(())` on JSAPI failure (there is a pending exception), and
/// `Ok((None, value))` if there was no matching string.
pub(crate) fn find_enum_value<'a, T>(
    cx: &mut JSContext,
    v: HandleValue,
    pairs: &'a [(&'static str, T)],
) -> Result<(Option<&'a T>, DOMString), ()> {
    if let Ok(search) = DOMString::from_js_string(cx, v) {
        let result = pairs
            .iter()
            .find(|(key, _)| search == *key)
            .map(|(_, ev)| ev);
        Ok((result, search))
    } else {
        Err(())
    }
}

/// Read the member `property` of a dictionary from `object`, with `[[Get]]` alone, as WebIDL says: a page sees
/// every other question through a proxy (issue #1975). A member that is missing is `undefined`.
/// Returns `Err(())` on JSAPI failure (there is a pending exception), and
/// `Ok(false)` if there is no object to read.
pub(crate) fn get_dictionary_property(
    cx: &mut JSContext,
    object: HandleObject,
    property: &CStr,
    rval: MutableHandleValue,
) -> Result<bool, ()> {
    if object.get().is_null() {
        return Ok(false);
    }

    if !JS_GetProperty(cx, object, property, rval) {
        return Err(());
    }

    Ok(true)
}

/// Set the property with name `property` from `object`.
/// Returns `Err(())` on JSAPI failure, or null object,
/// and Ok(()) otherwise
#[expect(clippy::result_unit_err)]
pub fn set_dictionary_property(
    cx: &mut JSContext,
    object: HandleObject,
    property: &CStr,
    value: HandleValue,
) -> Result<(), ()> {
    if object.get().is_null() {
        return Err(());
    }

    if unsafe { !JS_SetProperty(cx, object, property.as_ptr(), value) } {
        return Err(());
    }

    Ok(())
}

// SpiderMonkey's: it defines a property through `JS_DefineProperty`. Its only callers are in `dom/indexeddb/key.rs` in `script`, which is milestone 4's, and says what Boa does there.
#[cfg(feature = "spidermonkey")]
/// Define an own enumerable data property with name `property` on `object`.
/// Returns `Err(())` on JSAPI failure, or null object,
/// and Ok(()) otherwise.
#[expect(clippy::result_unit_err)]
pub fn define_dictionary_property(
    cx: &mut JSContext,
    object: HandleObject,
    property: &CStr,
    value: HandleValue,
) -> Result<(), ()> {
    if object.get().is_null() {
        return Err(());
    }

    if !JS_DefineProperty(
        cx,
        object,
        property,
        value,
        PropertyFlags::ENUMERABLE | PropertyFlags::WRITABLE | PropertyFlags::CONFIGURABLE,
    ) {
        return Err(());
    }

    Ok(())
}

/// Checks whether `object` has an own property named `property`.
/// Returns `Err(())` on JSAPI failure (there is a pending exception),
/// and `Ok(false)` for null objects or when the property is not own.
#[expect(clippy::result_unit_err)]
pub fn has_own_property(
    cx: &mut JSContext,
    object: HandleObject,
    property: &CStr,
) -> Result<bool, ()> {
    if object.get().is_null() {
        return Ok(false);
    }

    let mut found = false;
    if unsafe { !JS_HasOwnProperty(cx, object, property.as_ptr(), &mut found) } {
        return Err(());
    }

    Ok(found)
}

// SpiderMonkey's: its proxy machinery (whether a proxy has a property on its prototype); Boa's is `js::dom::proxy` (issue 20).
#[cfg(feature = "spidermonkey")]
/// Computes whether `proxy` has a property `id` on its prototype and stores
/// the result in `found`.
///
/// Returns a boolean indicating whether the check succeeded.
/// If `false` is returned then the value of `found` is unspecified.
pub fn has_property_on_prototype(
    cx: &mut JSContext,
    proxy: HandleObject,
    id: HandleId,
    found: &mut bool,
) -> bool {
    rooted!(&in(cx) let mut proto = ptr::null_mut::<JSObject>());
    if !JS_GetPrototype(cx, proxy, proto.handle_mut()) {
        return false;
    }
    assert!(!proto.is_null());
    unsafe { JS_HasPropertyById(cx, proto.handle(), id, found) }
}

pub trait CallPolicy {
    const INFO: CallPolicyInfo;
}
pub mod call_policies {
    use super::*;
    pub struct Normal;
    pub struct TargetClassMaybeCrossOrigin;
    pub struct LenientThis;
    pub struct LenientThisTargetClassMaybeCrossOrigin;
    pub struct CrossOriginCallable;
    impl CallPolicy for Normal {
        const INFO: CallPolicyInfo = CallPolicyInfo {
            lenient_this: false,
            needs_security_check_on_interface_match: false,
        };
    }
    impl CallPolicy for TargetClassMaybeCrossOrigin {
        const INFO: CallPolicyInfo = CallPolicyInfo {
            lenient_this: false,
            needs_security_check_on_interface_match: true,
        };
    }
    impl CallPolicy for LenientThis {
        const INFO: CallPolicyInfo = CallPolicyInfo {
            lenient_this: true,
            needs_security_check_on_interface_match: false,
        };
    }
    impl CallPolicy for LenientThisTargetClassMaybeCrossOrigin {
        const INFO: CallPolicyInfo = CallPolicyInfo {
            lenient_this: true,
            needs_security_check_on_interface_match: true,
        };
    }
    impl CallPolicy for CrossOriginCallable {
        const INFO: CallPolicyInfo = CallPolicyInfo {
            lenient_this: false,
            needs_security_check_on_interface_match: false,
        };
    }
}
/// Controls various details of an IDL operation, such as whether a
/// `[`[`LegacyLenientThis`][1]`]` attribute is specified and preconditions that
/// affect the outcome of the "[perform a security check][2]" steps.
///
/// [1]: https://heycam.github.io/webidl/#LegacyLenientThis
/// [2]: https://html.spec.whatwg.org/multipage/#integration-with-idl
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct CallPolicyInfo {
    /// Specifies whether a `[LegacyLenientThis]` attribute is specified on the
    /// interface member this operation is associated with.
    pub lenient_this: bool,
    /// Indicates whether a [security check][1] is required if the target object
    /// implements this operation's interface.
    ///
    /// Regardless of this value, performing a security check is always
    /// necessary if the target object doesn't implement this operation's
    /// interface.
    ///
    /// This field is `false` iff any of the following are true:
    ///
    ///  - The operation is not implemented by any cross-origin objects (i.e.,
    ///    any `Window` or `Location` objects).
    ///
    ///  - The operation is defined as cross origin (i.e., it's included in
    ///    [`CrossOriginProperties`][2]`(obj)`, given `obj` implementing the
    ///    operation's interface).
    ///
    /// [1]: https://html.spec.whatwg.org/multipage/#integration-with-idl
    /// [2]: https://html.spec.whatwg.org/multipage/#crossoriginproperties-(-o-)
    pub needs_security_check_on_interface_match: bool,
}

// SpiderMonkey's: the `this` check of every member, with its check of origin. Boa's is in `boa/utils.rs`
// (`may_reach`, and the `generic_cross_origin_*` functions for what another origin may reach).
#[cfg(feature = "spidermonkey")]
unsafe fn generic_call<D: DomTypes, const EXCEPTION_TO_REJECTION: bool>(
    cx: &mut JSContext,
    argc: libc::c_uint,
    vp: *mut JSVal,
    CallPolicyInfo {
        lenient_this,
        needs_security_check_on_interface_match,
    }: CallPolicyInfo,
    call: unsafe fn(
        *const JSJitInfo,
        &mut JSContext,
        HandleObject,
        *mut libc::c_void,
        u32,
        *mut JSVal,
    ) -> bool,
) -> bool {
    let args = unsafe { CallArgs::from_vp(vp, argc) };

    let info = unsafe { RUST_FUNCTION_VALUE_TO_JITINFO(JS_CALLEE(cx.raw_cx_no_gc(), vp)) };
    let proto_id = unsafe { (*info).__bindgen_anon_2.protoID };

    // <https://heycam.github.io/webidl/#es-operations>
    //
    // > To create an operation function, given an operation `op`, a namespace
    // > or interface `target`, and a Realm `realm`:
    // >
    // > 2. Let `steps` be the following series of steps, [...]
    // >
    // > 2.1.2.1. Let `esValue` be the `this` value, if it is not `null` or
    // >          `undefined`, or `realm`’s global object otherwise. [...]
    // >
    // > 2.1.2.2. If `esValue` is a platform object, then perform a security
    // >          check, passing `esValue`, `id`, and "method".
    // >
    // > 2.1.2.3. If `esValue` does not implement the interface `target`, throw
    // >          a `TypeError`. [...]
    //
    // <https://html.spec.whatwg.org/multipage/#integration-with-idl>
    //
    // > When perform a security check is invoked, with a `platformObject`,
    // > `identifier`, and `type`, run these steps:
    // >
    // > 1. If `platformObject` is not a `Window` or `Location` object, then
    // >    return.
    // >
    // > 2. For each `e` of `! CrossOriginProperties(platformObject)`:
    // >
    // > 2.1. If `SameValue(e.[[Property]], identifier)` is true, then:
    // >
    // > 2.1.1. If type is "method" and `e` has neither `[[NeedsGet]]` nor
    // >        `[[NeedsSet]]`, then return. [... ditto for other types]
    // >
    // > 3. If `! IsPlatformObjectSameOrigin(platformObject)` is false, then
    // >    throw a "SecurityError" `DOMException`.
    //
    // According to the above steps, the outcome of an IDL operation is
    // determined be the following boolean variables:
    //
    //  - `this_same_origin`: The current principals object subsumes that of
    //    `thisobj`
    //  - `this_class_cross_origin`: `thisobj`'s class provides a cross-origin
    //    member
    //  - `cross_origin_operation`: The tuple `(operation_name, operation_type)`
    //    (e.g., `("focus", "method")`) is a member of
    //    `CrossOriginProperties(thisobj)`
    //  - `this_implements_operation`: `thisobj`'s class implements the
    //    current operation.
    //
    // The Karnaugh-esque map of the expected outcome is shown below:
    //
    //                            this_same_origin
    //                                ,-------,
    //                            ,---+---+---+---,
    //                            | T | T | o | o |
    //                          ,-+---+---+---+---+
    //                          | | S | T | o | S |
    //  this_class_cross_origin | +---+---+---+---+-,
    //                          | | T | T | o | o | |
    //                          '-+---+---+---+---+ | cross_origin_operation
    //                            | T | T |   |   | |
    //                            '---+---+---+---+-'
    //                                    '-------'
    //                            this_implements_operation
    //
    //       T: TypeError (generated by WebIDL opration function step 2.1.2.3)
    //       S: SecurityError (generated by HTML security check step 3)
    //       o: OK
    //   blank: don't-care (impossible cases)
    //
    // Under some circumstances, we can rule out some cases from this map.
    // E.g., if the operation is known to be not implemented by any cross-origin
    // objects, `this_implements_operation → ¬this_class_cross_origin`, so in
    // this case, we don't have to perform the security check at all if
    // `thisobj`'s class implements the expected interface. `CallPolicyInfo::
    // needs_security_check_on_interface_match` indicates whether this applies.

    let thisobj = args.thisv();
    if !thisobj.get().is_null_or_undefined() && !thisobj.get().is_object() {
        // `thisobj` is not a platform object, so the security check is not
        // invoked in this case
        throw_invalid_this(cx, proto_id);
        return if EXCEPTION_TO_REJECTION {
            exception_to_promise(cx, args.rval())
        } else {
            false
        };
    }

    rooted!(&in(cx) let obj = if thisobj.get().is_object() {
        thisobj.get().to_object()
    } else {
        unsafe { GetNonCCWObjectGlobal(JS_CALLEE(cx.raw_cx_no_gc(), vp).to_object_or_null()) }
    });
    let depth = unsafe { (*info).__bindgen_anon_3.depth as usize };
    let proto_check = PrototypeCheck::Depth { depth, proto_id };
    let this = match unsafe { private_from_proto_check(cx, obj.get(), proto_check) } {
        Ok(val) => val,
        Err(()) => {
            // [this_implements_operation == false]
            //
            // For now, We don't check the conditions for `SecurityError` in
            // this case, following WebKit's behavior.
            //
            // FIXME: Implement a different browser or the specification's
            //        behavior? (They all differ subtly.) Some behavior is more
            //        challenging to implement - for example, implementing the
            //        specification's behavior requires `generic_call`'s code to
            //        have access to the current IDL operation's name and type
            //        and the target object's `CrossOriginProperties`.
            if lenient_this {
                unsafe {
                    debug_assert!(!JS_IsExceptionPending(cx));
                    *vp = UndefinedValue();
                }
                return true;
            } else {
                throw_invalid_this(cx, proto_id);
                return if EXCEPTION_TO_REJECTION {
                    exception_to_promise(cx, args.rval())
                } else {
                    false
                };
            }
        },
    };

    // [this_implements_operation == true]

    if needs_security_check_on_interface_match {
        let mut realm = js::realm::CurrentRealm::assert(cx);
        // [cross_origin_operation == false]
        if is_cross_origin_object::<D>(&mut realm, obj.handle()) &&
            !is_platform_object_same_origin(&realm, obj.handle())
        {
            // [this_class_cross_origin == true && this_same_origin == false]
            // Throw a `SecurityError` `DOMException`.
            // FIXME: `Handle<jsid>` could have a default constructor
            //        like `Handle<Value>::null`
            rooted!(&in(*realm) let mut void_jsid: jsid);
            let result = report_cross_origin_denial::<D>(&mut realm, void_jsid.handle(), "call");
            return if EXCEPTION_TO_REJECTION {
                exception_to_promise(cx, args.rval())
            } else {
                result
            };
        }
    } else {
        // [(cross_origin_operation == true && this_class_cross_origin == true)
        //  || cross_origin_operation == false && this_class_cross_origin == false]
    }

    unsafe { call(info, cx, obj.handle(), this as *mut libc::c_void, argc, vp) }
}

// SpiderMonkey's, which reads the `JSJitInfo` and the call policies; Boa's is in `boa/utils.rs`.
#[cfg(feature = "spidermonkey")]
/// Generic method of IDL interface.
///
/// # Safety
/// `cx` must point to a valid, non-null JSContext.
/// `vp` must point to a VALID, non-null JSVal.
pub(crate) unsafe extern "C" fn generic_method<
    D: DomTypes,
    Policy: CallPolicy,
    const EXCEPTION_TO_REJECTION: bool,
>(
    cx: *mut RawJSContext,
    argc: libc::c_uint,
    vp: *mut JSVal,
) -> bool {
    unsafe {
        // SAFETY: it is safe to construct a JSContext from engine hook.
        let mut cx = JSContext::from_ptr(NonNull::new(cx).unwrap());
        let cx = &mut cx;

        generic_call::<D, EXCEPTION_TO_REJECTION>(cx, argc, vp, Policy::INFO, CallJitMethodOp)
    }
}

// SpiderMonkey's, which reads the `JSJitInfo` and the call policies; Boa's is in `boa/utils.rs`.
#[cfg(feature = "spidermonkey")]
/// Generic getter of IDL interface.
///
/// # Safety
/// `cx` must point to a valid, non-null JSContext.
/// `vp` must point to a VALID, non-null JSVal.
pub(crate) unsafe extern "C" fn generic_getter<
    D: DomTypes,
    Policy: CallPolicy,
    const EXCEPTION_TO_REJECTION: bool,
>(
    cx: *mut RawJSContext,
    argc: libc::c_uint,
    vp: *mut JSVal,
) -> bool {
    unsafe {
        // SAFETY: it is safe to construct a JSContext from engine hook.
        let mut cx = JSContext::from_ptr(NonNull::new(cx).unwrap());
        let cx = &mut cx;

        generic_call::<D, EXCEPTION_TO_REJECTION>(cx, argc, vp, Policy::INFO, CallJitGetterOp)
    }
}

// SpiderMonkey's: its setter's result is `undefined`, which Boa's `generic_setter` returns by itself.
#[cfg(feature = "spidermonkey")]
unsafe fn call_setter(
    info: *const JSJitInfo,
    cx: &mut JSContext,
    handle: HandleObject,
    this: *mut libc::c_void,
    argc: u32,
    vp: *mut JSVal,
) -> bool {
    unsafe {
        if !CallJitSetterOp(info, cx, handle, this, argc, vp) {
            return false;
        }
        *vp = UndefinedValue();
    }
    true
}

// SpiderMonkey's, which reads the `JSJitInfo` and the call policies; Boa's is in `boa/utils.rs`.
#[cfg(feature = "spidermonkey")]
/// Generic setter of IDL interface.
///
/// # Safety
/// `cx` must point to a valid, non-null JSContext.
/// `vp` must point to a VALID, non-null JSVal.
pub(crate) unsafe extern "C" fn generic_setter<D: DomTypes, Policy: CallPolicy>(
    cx: *mut RawJSContext,
    argc: libc::c_uint,
    vp: *mut JSVal,
) -> bool {
    unsafe {
        // SAFETY: it is safe to construct a JSContext from engine hook.
        let mut cx = JSContext::from_ptr(NonNull::new(cx).unwrap());
        let cx = &mut cx;

        generic_call::<D, false>(cx, argc, vp, Policy::INFO, call_setter)
    }
}

// SpiderMonkey's: it reads the `JSJitInfo` of the callee. Boa's static entry points have no `JSJitInfo` and turn an
// exception into a rejection with `exception_to_promise`, in `boa/utils.rs` (`generic_static_promise_method`).
#[cfg(feature = "spidermonkey")]
/// <https://searchfox.org/mozilla-central/rev/7279a1df13a819be254fd4649e07c4ff93e4bd45/dom/bindings/BindingUtils.cpp#3300>
/// # Safety
///
/// `cx` must point to a valid, non-null JSContext.
/// `vp` must point to a VALID, non-null JSVal.
pub(crate) unsafe extern "C" fn generic_static_promise_method(
    cx: *mut RawJSContext,
    argc: libc::c_uint,
    vp: *mut JSVal,
) -> bool {
    unsafe {
        // SAFETY: it is safe to construct a JSContext from engine hook.
        let mut cx = JSContext::from_ptr(NonNull::new(cx).unwrap());
        let cx = &mut cx;

        let args = CallArgs::from_vp(vp, argc);

        let info = RUST_FUNCTION_VALUE_TO_JITINFO(JS_CALLEE(cx.raw_cx(), vp));
        assert!(!info.is_null());
        // TODO: we need safe wrappers for this in mozjs!
        // assert_eq!((*info)._bitfield_1, JSJitInfo_OpType::StaticMethod as u8)
        let static_fn = (*info).__bindgen_anon_1.staticMethod.unwrap();
        if static_fn(cx.raw_cx(), argc, vp) {
            return true;
        }
        exception_to_promise(cx, args.rval())
    }
}

// SpiderMonkey's, with a raw handle (what its generated `…_promise_wrapper` passes); Boa's is in `boa/utils.rs`.
#[cfg(feature = "spidermonkey")]
/// Coverts exception to promise rejection
///
/// <https://searchfox.org/mozilla-central/rev/b220e40ff2ee3d10ce68e07d8a8a577d5558e2a2/dom/bindings/BindingUtils.cpp#3315>
pub(crate) fn exception_to_promise(cx: &mut JSContext, rval: RawMutableHandleValue) -> bool {
    unsafe {
        rooted!(&in(cx) let mut exception = UndefinedValue());
        if !JS_GetPendingException(cx, exception.handle_mut()) {
            return false;
        }
        JS_ClearPendingException(cx);
        if let Some(promise) = NonNull::new(CallOriginalPromiseReject(cx, exception.handle())) {
            promise.to_jsval(cx, MutableHandleValue::from_raw(rval));
            true
        } else {
            // We just give up. Put the exception back.
            JS_SetPendingException(cx, exception.handle(), ExceptionStackBehavior::Capture);
            false
        }
    }
}

// SpiderMonkey's: the table of prototypes that it keeps in a reserved slot of a global. On Boa the world holds them (`set_world_prototype`, issue 10).
#[cfg(feature = "spidermonkey")]
/// Trace the resources held by reserved slots of a global object
///
/// # Safety
/// `tracer` must point to a valid, non-null JSTracer.
/// `obj` must point to a valid, non-null JSObject.
pub(crate) unsafe fn trace_global(tracer: *mut JSTracer, obj: *mut JSObject) {
    unsafe {
        let array = get_proto_or_iface_array(obj);
        for proto in (*array).iter() {
            if !proto.is_null() {
                trace_object(
                    tracer,
                    "prototype",
                    &*(proto as *const *mut JSObject as *const Heap<*mut JSObject>),
                );
            }
        }
    }
}

// SpiderMonkey's: a lazy hook of its global's class, for listing the names of the standard classes lazily: Boa's global has its own properties, so `Object.getOwnPropertyNames` lists them (docs/design/boa-swap/global-interfaces.md).
#[cfg(feature = "spidermonkey")]
/// Enumerate lazy properties of a global object.
/// Modeled after <https://github.com/mozilla/gecko-dev/blob/3fd619f47/dom/bindings/BindingUtils.cpp#L2814>
pub(crate) unsafe extern "C" fn enumerate_global(
    cx: *mut RawJSContext,
    obj: RawHandleObject,
    props: RawMutableHandleIdVector,
    enumerable_only: bool,
) -> bool {
    unsafe {
        assert!(JS_IsGlobalObject(obj.get()));
        JS_NewEnumerateStandardClasses(cx, obj, props, enumerable_only)
    }
}

// SpiderMonkey's: a lazy hook of its global's class, for listing the interface names of a window lazily: each interface object is a property of the global from the day the realm is made (`define_all_exposed_interfaces`, D7), non-enumerable, so there is nothing to list in its place.
#[cfg(feature = "spidermonkey")]
/// Enumerate lazy properties of a global object that is a Window.
/// <https://github.com/mozilla/gecko-dev/blob/3fd619f47/dom/base/nsGlobalWindowInner.cpp#3297>
pub(crate) unsafe extern "C" fn enumerate_window<D: DomTypes>(
    cx: *mut RawJSContext,
    obj: RawHandleObject,
    props: RawMutableHandleIdVector,
    enumerable_only: bool,
) -> bool {
    unsafe {
        let mut cx = JSContext::from_ptr(NonNull::new(cx).unwrap());
        if !enumerate_global(cx.raw_cx(), obj, props, enumerable_only) {
            return false;
        }

        if enumerable_only {
            // All WebIDL interface names are defined as non-enumerable, so there's
            // no point in checking them if we're only returning enumerable names.
            return true;
        }

        let obj = Handle::from_raw(obj);
        for (name, interface) in <D as DomHelpers<D>>::interface_map() {
            if !(interface.enabled)(&mut cx, obj) {
                continue;
            }
            let s = JS_AtomizeStringN(&cx, name.as_ptr() as *const c_char, name.len());
            rooted!(&in(cx) let id = StringId(s));
            if s.is_null() || !AppendToIdVector(props, id.handle()) {
                return false;
            }
        }
    }
    true
}

// SpiderMonkey's: a lazy hook of its global's class, for telling the JIT that a name may be made on first use: nothing is made on first use on Boa.
#[cfg(feature = "spidermonkey")]
/// Returns true if the resolve hook for this global may resolve the provided id.
/// <https://searchfox.org/mozilla-central/rev/f3c8c63a097b61bb1f01e13629b9514e09395947/dom/bindings/BindingUtils.cpp#2809>
/// <https://searchfox.org/mozilla-central/rev/f3c8c63a097b61bb1f01e13629b9514e09395947/js/public/Class.h#283-291>
pub(crate) unsafe extern "C" fn may_resolve_global(
    names: *const JSAtomState,
    id: PropertyKey,
    maybe_obj: *mut JSObject,
) -> bool {
    unsafe { JS_MayResolveStandardClass(names, id, maybe_obj) }
}

// SpiderMonkey's: a lazy hook of its global's class, for telling the JIT that an interface name may be made on first use: every interface object is there when the realm is made (`define_all_exposed_interfaces`, D7).
#[cfg(feature = "spidermonkey")]
/// Returns true if the resolve hook for this window may resolve the provided id.
/// <https://searchfox.org/mozilla-central/rev/f3c8c63a097b61bb1f01e13629b9514e09395947/dom/base/nsGlobalWindowInner.cpp#3275>
/// <https://searchfox.org/mozilla-central/rev/f3c8c63a097b61bb1f01e13629b9514e09395947/js/public/Class.h#283-291>
pub(crate) unsafe extern "C" fn may_resolve_window<D: DomTypes>(
    names: *const JSAtomState,
    id: PropertyKey,
    maybe_obj: *mut JSObject,
) -> bool {
    if unsafe { may_resolve_global(names, id, maybe_obj) } {
        return true;
    }

    let cx = Runtime::get()
        .expect("There must be a JSContext active")
        .as_ptr();
    let Ok(bytes) = (unsafe { latin1_bytes_from_id(cx, id) }) else {
        return false;
    };

    <D as DomHelpers<D>>::interface_map().contains_key(bytes)
}

// SpiderMonkey's: a lazy hook of its global's class, for making a standard class on first use: Boa's realm has them all when it is made.
#[cfg(feature = "spidermonkey")]
/// Resolve a lazy global property, for interface objects and named constructors.
pub(crate) unsafe extern "C" fn resolve_global(
    cx: *mut RawJSContext,
    obj: RawHandleObject,
    id: RawHandleId,
    rval: *mut bool,
) -> bool {
    unsafe {
        assert!(JS_IsGlobalObject(obj.get()));
        JS_ResolveStandardClass(cx, obj, id, rval)
    }
}

// SpiderMonkey's: a lazy hook of its global's class, for making an interface object or a named constructor on first use: `define_all_exposed_interfaces` of `Wrap` defines each one when the realm is made (D7), and the table of names is `InterfaceObjectMap`, as before.
#[cfg(feature = "spidermonkey")]
/// Resolve a lazy global property for a Window global.
pub(crate) unsafe extern "C" fn resolve_window<D: DomTypes>(
    cx: *mut RawJSContext,
    obj: RawHandleObject,
    id: RawHandleId,
    rval: *mut bool,
) -> bool {
    unsafe {
        let mut cx = JSContext::from_ptr(NonNull::new(cx).unwrap());
        if !resolve_global(cx.raw_cx(), obj, id, rval) {
            return false;
        }

        if *rval {
            return true;
        }
        let Ok(bytes) = latin1_bytes_from_id(cx.raw_cx(), *id) else {
            *rval = false;
            return true;
        };

        if let Some(interface) = <D as DomHelpers<D>>::interface_map().get(bytes) {
            (interface.define)(&mut cx, Handle::from_raw(obj));
            *rval = true;
        } else {
            *rval = false;
        }
    }
    true
}

// SpiderMonkey's: a helper of the lazy hooks above.
#[cfg(feature = "spidermonkey")]
/// Returns a slice of bytes corresponding to the bytes in the provided string id.
/// Returns an error if the id is not a string, or the string contains non-latin1 characters.
/// # Safety
/// The slice is only valid as long as the original id is not garbage collected.
unsafe fn latin1_bytes_from_id(cx: *mut RawJSContext, id: jsid) -> Result<&'static [u8], ()> {
    if !id.is_string() {
        return Err(());
    }

    let string = id.to_string();
    if !unsafe { JS_DeprecatedStringHasLatin1Chars(string) } {
        return Err(());
    }
    let mut length = 0;
    let ptr = unsafe { JS_GetLatin1StringCharsAndLength(cx, ptr::null(), string, &mut length) };
    assert!(!ptr.is_null());
    Ok(unsafe { slice::from_raw_parts(ptr, length) })
}

/// Returns a JSVal representing the frozen JavaScript array
pub fn to_frozen_array<T: ToJSValConvertible>(
    cx: &mut JSContext,
    convertibles: &[T],
    mut rval: MutableHandleValue,
) {
    convertibles.to_jsval(cx, rval.reborrow());

    rooted!(&in(cx) let obj = rval.to_object());
    unsafe { JS_FreezeObject(cx, obj.handle()) };
}
