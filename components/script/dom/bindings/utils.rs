/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Various utilities to glue JavaScript and the DOM implementation together.

use std::cell::RefCell;
use std::thread::LocalKey;

use js::context::JSContext;
#[cfg(not(feature = "spidermonkey"))]
use js::dom::interface::JsValue;
#[cfg(not(feature = "spidermonkey"))]
use js::dom::window_proxy_global;
#[cfg(feature = "spidermonkey")]
use js::glue::{IsWrapper, JSPrincipalsCallbacks, UnwrapObjectStatic};
#[cfg(not(feature = "spidermonkey"))]
use js::jsapi::JSObject;
#[cfg(feature = "spidermonkey")]
use js::jsapi::{
    CallArgs, DOMCallbacks, HandleObject as RawHandleObject, JSContext as RawJSContext, JSObject,
    JSString, MutableHandle as RawMutableHandle,
};
use js::realm::CurrentRealm;
#[cfg(not(feature = "spidermonkey"))]
use js::rust::{HandleObject, MutableHandleValue};
#[cfg(feature = "spidermonkey")]
use js::rust::{HandleObject, get_object_class, is_dom_class};
use script_bindings::interfaces::{DomHelpers, Interface};
use script_bindings::reflector::{DomObject, DomObjectWrap, reflect_dom_object};
use script_bindings::settings_stack::StackEntry;

use crate::DomTypes;
use crate::dom::bindings::codegen::{InterfaceObjectMap, PrototypeList};
use crate::dom::bindings::constructor::call_html_constructor;
use crate::dom::bindings::conversions::DerivedFrom;
use crate::dom::bindings::error::{Error, report_pending_exception, throw_dom_exception};
#[cfg(not(feature = "spidermonkey"))]
use crate::dom::bindings::inheritance::Castable;
#[cfg(feature = "spidermonkey")]
use crate::dom::bindings::principals::PRINCIPALS_CALLBACKS;
use crate::dom::bindings::root::DomRoot;
use crate::dom::bindings::settings_stack;
#[cfg(not(feature = "spidermonkey"))]
use crate::dom::dissimilaroriginwindow::DissimilarOriginWindow;
use crate::dom::globalscope::GlobalScope;
#[cfg(not(feature = "spidermonkey"))]
use crate::dom::window::Window;
#[cfg(not(feature = "spidermonkey"))]
use crate::dom::windowproxy::WindowProxy;
#[cfg(feature = "spidermonkey")]
use crate::dom::windowproxy::WindowProxyHandler;
use crate::event_loop::script_thread::ScriptThread;

#[derive(JSTraceable, MallocSizeOf)]
/// Static data associated with a global object.
pub(crate) struct GlobalStaticData {
    // SpiderMonkey's: the proxy handler of the `WindowProxy`, which is a proxy there. On Boa the `WindowProxy` is
    // a plain object (issue 6 of milestone 4), which does the cross-origin half itself (`js::dom`).
    #[cfg(feature = "spidermonkey")]
    #[ignore_malloc_size_of = "WindowProxyHandler does not properly implement it anyway"]
    /// The WindowProxy proxy handler for this global.
    pub(crate) windowproxy_handler: &'static WindowProxyHandler,
}

impl GlobalStaticData {
    /// Creates a new GlobalStaticData.
    pub(crate) fn new() -> GlobalStaticData {
        GlobalStaticData {
            #[cfg(feature = "spidermonkey")]
            windowproxy_handler: WindowProxyHandler::proxy_handler(),
        }
    }
}

pub(crate) use script_bindings::utils::*;

/// Returns wether `obj` is a platform object using static unwrap
/// <https://heycam.github.io/webidl/#dfn-platform-object>
// SpiderMonkey's: the memory reporter asks it (`is_dom_object` of `engine/init.rs`); Boa has no such callback.
#[cfg(feature = "spidermonkey")]
pub(crate) fn is_platform_object_static(obj: *mut JSObject) -> bool {
    is_platform_object(obj, &|o| unsafe { UnwrapObjectStatic(o) })
}

#[cfg(feature = "spidermonkey")]
fn is_platform_object(
    obj: *mut JSObject,
    unwrap_obj: &dyn Fn(*mut JSObject) -> *mut JSObject,
) -> bool {
    unsafe {
        // Fast-path the common case
        let mut clasp = get_object_class(obj);
        if is_dom_class(&*clasp) {
            return true;
        }
        // Now for simplicity check for security wrappers before anything else
        if IsWrapper(obj) {
            let unwrapped_obj = unwrap_obj(obj);
            if unwrapped_obj.is_null() {
                return false;
            }
            clasp = get_object_class(obj);
        }
        // TODO also check if JS_IsArrayBufferObject
        is_dom_class(&*clasp)
    }
}

// SpiderMonkey's: the class callbacks of `SetDOMCallbacks`. Boa has no classes to ask (`boa/runtime/script_runtime.rs`).
#[cfg(feature = "spidermonkey")]
unsafe extern "C" fn instance_class_has_proto_at_depth(
    clasp: *const js::jsapi::JSClass,
    proto_id: u32,
    depth: u32,
) -> bool {
    let domclass: *const DOMJSClass = clasp as *const _;
    let domclass = unsafe { &*domclass };
    domclass.dom_class.interface_chain[depth as usize] as u32 == proto_id
}

/// <https://searchfox.org/mozilla-central/rev/c18faaae88b30182e487fa3341bc7d923e22f23a/xpcom/base/CycleCollectedJSRuntime.cpp#792>
#[cfg(feature = "spidermonkey")]
unsafe extern "C" fn instance_class_is_error(clasp: *const js::jsapi::JSClass) -> bool {
    if !is_dom_class(unsafe { &*clasp }) {
        return false;
    }
    let domclass: *const DOMJSClass = clasp as *const _;
    let domclass = unsafe { &*domclass };
    let root_interface = domclass.dom_class.interface_chain[0] as u32;
    // TODO: support checking bare Exception prototype as well.
    root_interface == PrototypeList::ID::DOMException as u32
}

#[cfg(feature = "spidermonkey")]
unsafe extern "C" fn extract_exception_info(
    _cx: *mut RawJSContext,
    _obj: RawHandleObject,
    is_exception: *mut bool,
    _file_name: RawMutableHandle<*mut JSString>,
    _line_number: *mut u32,
    _column_number: *mut u32,
    _message: RawMutableHandle<*mut JSString>,
) -> bool {
    // This is dummy impl as done in JSShell: https://phabricator.services.mozilla.com/D257487
    // TODO: https://github.com/servo/servo/issues/47619
    unsafe {
        *is_exception = false;
    }
    true
}

#[cfg(feature = "spidermonkey")]
pub(crate) const DOM_CALLBACKS: DOMCallbacks = DOMCallbacks {
    instanceClassMatchesProto: Some(instance_class_has_proto_at_depth),
    instanceClassIsError: Some(instance_class_is_error),
    extractExceptionInfo: Some(extract_exception_info),
};

/// Eagerly define all relevant WebIDL interface constructors on the
/// provided global object.
#[cfg(feature = "spidermonkey")]
pub(crate) fn define_all_exposed_interfaces(cx: &mut CurrentRealm, global: &GlobalScope) {
    for (_, interface) in &InterfaceObjectMap::MAP {
        (interface.define)(cx, global.reflector().get_jsobject());
    }
}

/// Nothing on Boa: the generated `Wrap` of every global has the interfaces defined when a script first names them
/// (`script_bindings::interface::defer_all_exposed_interfaces`), which needs no hook of the global's class.
#[cfg(not(feature = "spidermonkey"))]
pub(crate) fn define_all_exposed_interfaces(_: &mut CurrentRealm, _: &GlobalScope) {}

impl DomHelpers<crate::DomTypeHolder> for crate::DomTypeHolder {
    fn throw_dom_exception(
        cx: &mut JSContext,
        global: &<crate::DomTypeHolder as DomTypes>::GlobalScope,
        result: Error,
    ) {
        throw_dom_exception(cx, global, result)
    }

    #[cfg(feature = "spidermonkey")]
    fn call_html_constructor<
        T: DerivedFrom<<crate::DomTypeHolder as DomTypes>::Element> + DomObject,
    >(
        cx: &mut JSContext,
        args: &CallArgs,
        global: &<crate::DomTypeHolder as DomTypes>::GlobalScope,
        proto_id: PrototypeList::ID,
        creator: unsafe fn(&mut JSContext, HandleObject, *mut ProtoOrIfaceArray),
    ) -> bool {
        call_html_constructor::<T>(cx, args, global, proto_id, creator)
    }

    /// The same on Boa, with the six arguments of `script_bindings`'s trait: `new.target`, the interface's
    /// `CreateInterfaceObjects` and the result as values (`boa/bindings/constructor.rs`).
    #[cfg(not(feature = "spidermonkey"))]
    fn call_html_constructor<
        T: DerivedFrom<<crate::DomTypeHolder as DomTypes>::Element> + DomObject,
    >(
        cx: &mut JSContext,
        new_target: &JsValue,
        global: &<crate::DomTypeHolder as DomTypes>::GlobalScope,
        proto_id: PrototypeList::ID,
        creator: fn(&mut JSContext, HandleObject),
        rval: MutableHandleValue,
    ) -> bool {
        call_html_constructor::<T>(cx, new_target, global, proto_id, creator, rval)
    }

    #[cfg(not(feature = "spidermonkey"))]
    #[expect(unsafe_code)]
    fn window_proxy_of_object(object: *mut JSObject) -> Option<DomRoot<WindowProxy>> {
        let global = window_proxy_global(object);
        if global.is_null() {
            return None;
        }
        // SAFETY: a window proxy points at the global object of a window, which it keeps alive.
        let global = unsafe { GlobalScope::from_object(global) };
        if let Some(window) = global.downcast::<Window>() {
            return window.window_proxy_if_any();
        }
        global
            .downcast::<DissimilarOriginWindow>()
            .map(DissimilarOriginWindow::window_proxy)
    }

    fn settings_stack() -> &'static LocalKey<RefCell<Vec<StackEntry<crate::DomTypeHolder>>>> {
        &settings_stack::STACK
    }

    // Not on Boa: its principals are in the realm's host data (`script_bindings::principals`), and no callback
    // table is handed to the engine.
    #[cfg(feature = "spidermonkey")]
    fn principals_callbacks() -> &'static JSPrincipalsCallbacks {
        &PRINCIPALS_CALLBACKS
    }

    fn interface_map() -> &'static phf::Map<&'static [u8], Interface> {
        &InterfaceObjectMap::MAP
    }

    fn push_new_element_queue() {
        ScriptThread::custom_element_reaction_stack().push_new_element_queue()
    }
    fn pop_current_element_queue(cx: &mut JSContext) {
        ScriptThread::custom_element_reaction_stack().pop_current_element_queue(cx)
    }

    fn reflect_dom_object<T, U>(cx: &mut JSContext, obj: Box<T>, global: &U) -> DomRoot<T>
    where
        T: DomObject + DomObjectWrap<crate::DomTypeHolder>,
        U: DerivedFrom<GlobalScope>,
    {
        reflect_dom_object(cx, obj, global)
    }

    fn report_pending_exception(cx: &mut CurrentRealm) {
        report_pending_exception(cx)
    }
}
