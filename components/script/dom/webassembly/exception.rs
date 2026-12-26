/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use dom_struct::dom_struct;
use js::context::JSContext;
use js::conversions::ToJSValConvertible;
use js::jsapi::{Heap, JSObject};
use js::jsval::JSVal;
use js::rust::{CustomAutoRooterGuard, HandleObject, MutableHandleValue};
use js::wasm;
use script_bindings::reflector::{DomObject, Reflector, reflect_dom_object_with_proto};

use crate::dom::bindings::codegen::Bindings::WebAssemblyBinding::{
    ExceptionMethods, ExceptionOptions,
};
use crate::dom::bindings::error::{Error, Fallible};
use crate::dom::bindings::root::DomRoot;
use crate::dom::globalscope::GlobalScope;
use crate::dom::tag::Tag;

/// <https://webassembly.github.io/spec/js-api/#runtime-exceptions>
#[dom_struct]
pub(crate) struct Exception {
    reflector_: Reflector,
    /// What `js::wasm` knows the exception by.
    #[ignore_malloc_size_of = "the engine's heap"]
    handle: Heap<*mut JSObject>,
}

impl Exception {
    /// The `Exception` of a handle of `js::wasm`, which it is told about.
    pub(crate) fn new(
        cx: &mut JSContext,
        global: &GlobalScope,
        proto: Option<HandleObject>,
        handle: *mut JSObject,
    ) -> Fallible<DomRoot<Exception>> {
        js::rooted!(&in(cx) let handle = handle);
        let exception = reflect_dom_object_with_proto(
            cx,
            Box::new(Exception {
                reflector_: Reflector::new(),
                handle: Heap::default(),
            }),
            global,
            proto,
        );
        exception.handle.set(handle.get());
        wasm::exception_bind(cx, handle.get(), exception.reflector().get_jsobject().get())
            .map_err(|()| Error::JSFailed)?;
        Ok(exception)
    }
}

impl ExceptionMethods<crate::DomTypeHolder> for Exception {
    /// <https://webassembly.github.io/spec/js-api/#dom-exception-exception>
    fn Constructor(
        cx: &mut JSContext,
        global: &GlobalScope,
        proto: Option<HandleObject>,
        exception_tag: &Tag,
        payload: CustomAutoRooterGuard<Vec<JSVal>>,
        // No stack is kept, which the standard allows with `traceStack` too.
        _options: &ExceptionOptions,
    ) -> Fallible<DomRoot<Exception>> {
        let handle = wasm::exception_new(cx, exception_tag.handle(), &payload)
            .map_err(|()| Error::JSFailed)?;
        Exception::new(cx, global, proto, handle)
    }

    /// <https://webassembly.github.io/spec/js-api/#dom-exception-getarg>
    fn GetArg(
        &self,
        cx: &mut JSContext,
        exception_tag: &Tag,
        index: u32,
        mut rval: MutableHandleValue,
    ) -> Fallible<()> {
        rval.set(
            wasm::exception_get_arg(cx, self.handle.get(), exception_tag.handle(), index)
                .map_err(|()| Error::JSFailed)?,
        );
        Ok(())
    }

    /// <https://webassembly.github.io/spec/js-api/#dom-exception-is>
    fn Is(&self, cx: &mut JSContext, exception_tag: &Tag) -> Fallible<bool> {
        wasm::exception_is(cx, self.handle.get(), exception_tag.handle())
            .map_err(|()| Error::JSFailed)
    }

    /// <https://webassembly.github.io/spec/js-api/#dom-exception-stack>
    fn GetStack(&self, cx: &mut JSContext, rval: MutableHandleValue) {
        ().to_jsval(cx, rval);
    }
}
