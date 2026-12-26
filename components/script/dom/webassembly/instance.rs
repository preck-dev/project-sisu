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
use script_bindings::reflector::{Reflector, reflect_dom_object_with_proto};

use crate::dom::bindings::codegen::Bindings::WebAssemblyBinding::InstanceMethods;
use crate::dom::bindings::error::{Error, Fallible};
use crate::dom::bindings::root::DomRoot;
use crate::dom::globalscope::GlobalScope;
use crate::dom::module::Module;
use crate::dom::webassembly;

/// <https://webassembly.github.io/spec/js-api/#instances>
#[dom_struct]
pub(crate) struct Instance {
    reflector_: Reflector,
    #[ignore_malloc_size_of = "the engine's heap"]
    exports: Heap<*mut JSObject>,
}

impl Instance {
    /// An `Instance` with the exports object that `js::wasm::instantiate` has just made.
    pub(crate) fn new(
        cx: &mut JSContext,
        global: &GlobalScope,
        proto: Option<HandleObject>,
        exports: *mut JSObject,
    ) -> DomRoot<Instance> {
        js::rooted!(&in(cx) let exports = exports);
        let instance = reflect_dom_object_with_proto(
            cx,
            Box::new(Instance {
                reflector_: Reflector::new(),
                exports: Heap::default(),
            }),
            global,
            proto,
        );
        instance.exports.set(exports.get());
        instance
    }
}

impl InstanceMethods<crate::DomTypeHolder> for Instance {
    /// <https://webassembly.github.io/spec/js-api/#dom-instance-instance>
    fn Constructor(
        cx: &mut JSContext,
        global: &GlobalScope,
        proto: Option<HandleObject>,
        module: &Module,
        import_object: Option<*mut JSObject>,
    ) -> Fallible<DomRoot<Instance>> {
        webassembly::set_up();
        let exports = wasm::instantiate(cx, module.compiled(), import_object)
            .map_err(|()| Error::JSFailed)?;
        Ok(Instance::new(cx, global, proto, exports))
    }

    /// <https://webassembly.github.io/spec/js-api/#dom-instance-exports>
    fn Exports(&self, _: &mut JSContext, mut rval: MutableHandleObject) {
        rval.set(self.exports.get());
    }
}
