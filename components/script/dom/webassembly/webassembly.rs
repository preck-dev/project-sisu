/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use js::context::JSContext;
use js::conversions::ToJSValConvertible;
use js::jsapi::JSObject;
use js::jsval::UndefinedValue;
use js::{rooted, wasm};
use script_bindings::buffer_source::get_buffer_source_copy;

use crate::dom::bindings::codegen::Bindings::WebAssemblyBinding::{
    WebAssemblyInstantiatedSource, WebAssemblyMethods,
};
use crate::dom::bindings::codegen::UnionTypes::ArrayBufferViewOrArrayBuffer;
use crate::dom::bindings::error::{Error, Fallible};
use crate::dom::bindings::reflector::DomGlobal;
use crate::dom::bindings::root::Dom;
use crate::dom::globalscope::GlobalScope;
use crate::dom::instance::Instance;
use crate::dom::module::{self, Module};
use crate::dom::promise::{Promise, RootedPromise};

/// <https://webassembly.github.io/spec/js-api/#webassembly-namespace>
pub(crate) struct WebAssembly;

/// What `instantiate(bytes, …)` resolves with, made in the job that has read the imports.
fn instantiated_source(
    cx: &mut JSContext,
    compiled: &wasm::Module,
    exports: *mut JSObject,
) -> Option<*mut JSObject> {
    rooted!(&in(cx) let exports = exports);
    // The job runs in the realm of the `instantiate` that queued it.
    let global = {
        let mut realm = js::realm::CurrentRealm::assert(cx);
        GlobalScope::from_current_realm(&mut realm)
    };
    let module = Module::new(cx, &global, None, compiled.clone());
    let instance = Instance::new(cx, &global, None, exports.get());
    rooted!(&in(cx) let mut value = UndefinedValue());
    WebAssemblyInstantiatedSource {
        instance: Dom::from_ref(&*instance),
        module: Dom::from_ref(&*module),
    }
    .to_jsval(cx, value.handle_mut());
    Some(value.to_object())
}

impl WebAssemblyMethods<crate::DomTypeHolder> for WebAssembly {
    /// <https://webassembly.github.io/spec/js-api/#dom-webassembly-validate>
    fn Validate(_: &GlobalScope, bytes: ArrayBufferViewOrArrayBuffer) -> bool {
        wasm::validate(&get_buffer_source_copy((&bytes).into()))
    }

    /// <https://webassembly.github.io/spec/js-api/#dom-webassembly-compile>
    fn Compile(
        cx: &mut JSContext,
        global: &GlobalScope,
        bytes: ArrayBufferViewOrArrayBuffer,
    ) -> Fallible<RootedPromise> {
        module::compile_to_promise(cx, global, &bytes, |cx, promise, compiled| {
            let module = Module::new(cx, &promise.global(), None, compiled);
            promise.resolve_native(cx, &module);
        })
    }

    /// <https://webassembly.github.io/spec/js-api/#dom-webassembly-instantiate>
    fn Instantiate(
        cx: &mut JSContext,
        global: &GlobalScope,
        bytes: ArrayBufferViewOrArrayBuffer,
        import_object: Option<*mut JSObject>,
    ) -> Fallible<RootedPromise> {
        // The imports are read once the module is compiled.
        rooted!(&in(cx) let imports = import_object.unwrap_or(std::ptr::null_mut()));
        let slot = wasm::Compiled::default();
        let filled = slot.clone();
        let compiled =
            module::compile_to_promise(cx, global, &bytes, move |cx, promise, module| {
                let _ = filled.set(module);
                promise.resolve_native(cx, &());
            })?;
        let instantiated = wasm::instantiate_after(
            cx,
            compiled.promise_obj().get(),
            slot,
            (!imports.get().is_null()).then(|| imports.get()),
            instantiated_source,
        )
        .map_err(|()| Error::JSFailed)?;
        rooted!(&in(cx) let instantiated = js::jsval::ObjectValue(instantiated));
        let promise = Promise::new(cx, global);
        promise.resolve(cx, instantiated.handle());
        Ok(promise)
    }

    /// <https://webassembly.github.io/spec/js-api/#dom-webassembly-instantiate-moduleobject-importobject>
    fn Instantiate_(
        cx: &mut JSContext,
        global: &GlobalScope,
        module_object: &Module,
        import_object: Option<*mut JSObject>,
    ) -> Fallible<RootedPromise> {
        let exports = wasm::instantiate(cx, module_object.compiled(), import_object)
            .map_err(|()| Error::JSFailed)?;
        let instance = Instance::new(cx, global, None, exports);
        let promise = Promise::new(cx, global);
        promise.resolve_native(cx, &instance);
        Ok(promise)
    }
}
