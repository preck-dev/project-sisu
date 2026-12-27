/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use dom_struct::dom_struct;
use js::context::JSContext;
use js::jsapi::{Heap, JSObject};
use js::rust::{HandleObject, HandleValue, MutableHandleValue};
use js::wasm;
use script_bindings::reflector::{DomObject, Reflector, reflect_dom_object_with_proto};

use crate::dom::bindings::codegen::Bindings::WebAssemblyBinding::{
    GlobalDescriptor, GlobalMethods, ValueType,
};
use crate::dom::bindings::error::{Error, Fallible};
use crate::dom::bindings::root::DomRoot;
use crate::dom::globalscope::GlobalScope;

/// The type that `js::wasm` has for one of the interface's.
pub(crate) fn value_kind(value: ValueType) -> wasm::ValueKind {
    match value {
        ValueType::I32 => wasm::ValueKind::I32,
        ValueType::I64 => wasm::ValueKind::I64,
        ValueType::F32 => wasm::ValueKind::F32,
        ValueType::F64 => wasm::ValueKind::F64,
        ValueType::V128 => wasm::ValueKind::V128,
        ValueType::Externref => wasm::ValueKind::ExternRef,
        ValueType::Anyfunc => wasm::ValueKind::FuncRef,
    }
}

/// <https://webassembly.github.io/spec/js-api/#globals>
#[dom_struct]
pub(crate) struct Global {
    reflector_: Reflector,
    /// What `js::wasm` knows the global by.
    #[ignore_malloc_size_of = "the engine's heap"]
    handle: Heap<*mut JSObject>,
}

impl Global {
    /// The `Global` of a handle of `js::wasm`, which it is told about.
    pub(crate) fn new(
        cx: &mut JSContext,
        global: &GlobalScope,
        proto: Option<HandleObject>,
        handle: *mut JSObject,
    ) -> DomRoot<Global> {
        js::rooted!(&in(cx) let handle = handle);
        let object = reflect_dom_object_with_proto(
            cx,
            Box::new(Global {
                reflector_: Reflector::new(),
                handle: Heap::default(),
            }),
            global,
            proto,
        );
        object.handle.set(handle.get());
        wasm::bind(handle.get(), object.reflector().get_jsobject().get());
        object
    }
}

impl GlobalMethods<crate::DomTypeHolder> for Global {
    /// <https://webassembly.github.io/spec/js-api/#dom-global-global>
    fn Constructor(
        cx: &mut JSContext,
        global: &GlobalScope,
        proto: Option<HandleObject>,
        descriptor: &GlobalDescriptor,
        v: HandleValue,
    ) -> Fallible<DomRoot<Global>> {
        let kind = value_kind(descriptor.value);
        let handle = wasm::global_new(cx, kind, descriptor.mutable, v.get())
            .map_err(|()| Error::JSFailed)?;
        Ok(Global::new(cx, global, proto, handle))
    }

    /// <https://webassembly.github.io/spec/js-api/#dom-global-valueof>
    fn ValueOf(&self, cx: &mut JSContext, rval: MutableHandleValue) -> Fallible<()> {
        self.GetValue(cx, rval)
    }

    /// <https://webassembly.github.io/spec/js-api/#dom-global-value>
    fn GetValue(&self, cx: &mut JSContext, mut rval: MutableHandleValue) -> Fallible<()> {
        rval.set(wasm::global_get(cx, self.handle.get()).map_err(|()| Error::JSFailed)?);
        Ok(())
    }

    /// <https://webassembly.github.io/spec/js-api/#dom-global-value>
    fn SetValue(&self, cx: &mut JSContext, value: HandleValue) -> Fallible<()> {
        wasm::global_set(cx, self.handle.get(), value.get()).map_err(|()| Error::JSFailed)
    }
}
