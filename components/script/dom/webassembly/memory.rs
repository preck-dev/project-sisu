/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use dom_struct::dom_struct;
use js::context::JSContext;
use js::jsapi::{Heap, JSObject};
use js::rust::{HandleObject, MutableHandleObject};
use js::wasm;
use script_bindings::reflector::{DomObject, Reflector, reflect_dom_object_with_proto};

use crate::dom::bindings::codegen::Bindings::WebAssemblyBinding::{
    MemoryDescriptor, MemoryMethods,
};
use crate::dom::bindings::error::{Error, Fallible};
use crate::dom::bindings::root::DomRoot;
use crate::dom::globalscope::GlobalScope;

/// <https://webassembly.github.io/spec/js-api/#memories>
#[dom_struct]
pub(crate) struct Memory {
    reflector_: Reflector,
    /// What `js::wasm` knows the memory by.
    #[ignore_malloc_size_of = "the engine's heap"]
    handle: Heap<*mut JSObject>,
}

impl Memory {
    /// The `Memory` of a handle of `js::wasm`, which it is told about.
    pub(crate) fn new(
        cx: &mut JSContext,
        global: &GlobalScope,
        proto: Option<HandleObject>,
        handle: *mut JSObject,
    ) -> DomRoot<Memory> {
        js::rooted!(&in(cx) let handle = handle);
        let memory = reflect_dom_object_with_proto(
            cx,
            Box::new(Memory {
                reflector_: Reflector::new(),
                handle: Heap::default(),
            }),
            global,
            proto,
        );
        memory.handle.set(handle.get());
        wasm::bind(handle.get(), memory.reflector().get_jsobject().get());
        memory
    }
}

impl MemoryMethods<crate::DomTypeHolder> for Memory {
    /// <https://webassembly.github.io/spec/js-api/#dom-memory-memory>
    fn Constructor(
        cx: &mut JSContext,
        global: &GlobalScope,
        proto: Option<HandleObject>,
        descriptor: &MemoryDescriptor,
    ) -> Fallible<DomRoot<Memory>> {
        if descriptor.shared {
            return Err(Error::Type(c"shared memory is not supported".to_owned()));
        }
        let handle = wasm::memory_new(cx, descriptor.initial, descriptor.maximum)
            .map_err(|()| Error::JSFailed)?;
        Ok(Memory::new(cx, global, proto, handle))
    }

    /// <https://webassembly.github.io/spec/js-api/#dom-memory-grow>
    fn Grow(&self, cx: &mut JSContext, delta: u32) -> Fallible<u32> {
        wasm::memory_grow(cx, self.handle.get(), delta).map_err(|()| Error::JSFailed)
    }

    /// <https://webassembly.github.io/spec/js-api/#dom-memory-buffer>
    fn GetBuffer(&self, cx: &mut JSContext, mut rval: MutableHandleObject) -> Fallible<()> {
        rval.set(wasm::memory_buffer(cx, self.handle.get()).map_err(|()| Error::JSFailed)?);
        Ok(())
    }

    /// <https://webassembly.github.io/spec/js-api/#dom-memory-tofixedlengthbuffer>
    fn ToFixedLengthBuffer(
        &self,
        cx: &mut JSContext,
        mut rval: MutableHandleObject,
    ) -> Fallible<()> {
        rval.set(
            wasm::memory_fixed_buffer(cx, self.handle.get()).map_err(|()| Error::JSFailed)?,
        );
        Ok(())
    }

    /// <https://webassembly.github.io/spec/js-api/#dom-memory-toresizablebuffer>
    fn ToResizableBuffer(
        &self,
        cx: &mut JSContext,
        mut rval: MutableHandleObject,
    ) -> Fallible<()> {
        rval.set(
            wasm::memory_resizable_buffer(cx, self.handle.get()).map_err(|()| Error::JSFailed)?,
        );
        Ok(())
    }
}
