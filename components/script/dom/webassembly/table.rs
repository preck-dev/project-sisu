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
    TableDescriptor, TableKind, TableMethods,
};
use crate::dom::bindings::error::{Error, Fallible};
use crate::dom::bindings::root::DomRoot;
use crate::dom::globalscope::GlobalScope;

/// <https://webassembly.github.io/spec/js-api/#tables>
#[dom_struct]
pub(crate) struct Table {
    reflector_: Reflector,
    /// What `js::wasm` knows the table by.
    #[ignore_malloc_size_of = "the engine's heap"]
    handle: Heap<*mut JSObject>,
}

impl Table {
    /// The `Table` of a handle of `js::wasm`, which it is told about.
    pub(crate) fn new(
        cx: &mut JSContext,
        global: &GlobalScope,
        proto: Option<HandleObject>,
        handle: *mut JSObject,
    ) -> DomRoot<Table> {
        js::rooted!(&in(cx) let handle = handle);
        let table = reflect_dom_object_with_proto(
            cx,
            Box::new(Table {
                reflector_: Reflector::new(),
                handle: Heap::default(),
            }),
            global,
            proto,
        );
        table.handle.set(handle.get());
        wasm::bind(handle.get(), table.reflector().get_jsobject().get());
        table
    }
}

impl TableMethods<crate::DomTypeHolder> for Table {
    /// <https://webassembly.github.io/spec/js-api/#dom-table-table>
    fn Constructor(
        cx: &mut JSContext,
        global: &GlobalScope,
        proto: Option<HandleObject>,
        descriptor: &TableDescriptor,
        value: HandleValue,
    ) -> Fallible<DomRoot<Table>> {
        let element = match descriptor.element {
            TableKind::Anyfunc => wasm::ValueKind::FuncRef,
            TableKind::Externref => wasm::ValueKind::ExternRef,
        };
        let handle = wasm::table_new(
            cx,
            element,
            descriptor.initial,
            descriptor.maximum,
            Some(value.get()),
        )
        .map_err(|()| Error::JSFailed)?;
        Ok(Table::new(cx, global, proto, handle))
    }

    /// <https://webassembly.github.io/spec/js-api/#dom-table-grow>
    fn Grow(&self, cx: &mut JSContext, delta: u32) -> Fallible<u32> {
        wasm::table_grow(cx, self.handle.get(), delta, None).map_err(|()| Error::JSFailed)
    }

    /// <https://webassembly.github.io/spec/js-api/#dom-table-grow>
    fn Grow_(&self, cx: &mut JSContext, delta: u32, value: HandleValue) -> Fallible<u32> {
        wasm::table_grow(cx, self.handle.get(), delta, Some(value.get()))
            .map_err(|()| Error::JSFailed)
    }

    /// <https://webassembly.github.io/spec/js-api/#dom-table-get>
    fn Get(&self, cx: &mut JSContext, index: u32, mut rval: MutableHandleValue) -> Fallible<()> {
        rval.set(wasm::table_get(cx, self.handle.get(), index).map_err(|()| Error::JSFailed)?);
        Ok(())
    }

    /// <https://webassembly.github.io/spec/js-api/#dom-table-set>
    fn Set(&self, cx: &mut JSContext, index: u32) -> Fallible<()> {
        wasm::table_set(cx, self.handle.get(), index, None).map_err(|()| Error::JSFailed)
    }

    /// <https://webassembly.github.io/spec/js-api/#dom-table-set>
    fn Set_(&self, cx: &mut JSContext, index: u32, value: HandleValue) -> Fallible<()> {
        wasm::table_set(cx, self.handle.get(), index, Some(value.get()))
            .map_err(|()| Error::JSFailed)
    }

    /// <https://webassembly.github.io/spec/js-api/#dom-table-length>
    fn GetLength(&self, cx: &mut JSContext) -> Fallible<u32> {
        wasm::table_length(cx, self.handle.get()).map_err(|()| Error::JSFailed)
    }
}
