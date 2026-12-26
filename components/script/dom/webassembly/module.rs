/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use dom_struct::dom_struct;
use js::context::JSContext;
use js::rust::{HandleObject, MutableHandleObject};
use js::wasm;
use script_bindings::buffer_source::get_buffer_source_copy;
use script_bindings::reflector::{Reflector, reflect_dom_object_with_proto};

use crate::dom::bindings::codegen::Bindings::WebAssemblyBinding::{
    ImportExportKind, ModuleExportDescriptor, ModuleImportDescriptor, ModuleMethods,
};
use crate::dom::bindings::codegen::UnionTypes::ArrayBufferViewOrArrayBuffer;
use crate::dom::bindings::error::{Error, Fallible};
use crate::dom::bindings::root::DomRoot;
use crate::dom::bindings::str::{DOMString, USVString};
use crate::dom::globalscope::GlobalScope;
use crate::dom::security::csp::CspReporting;

/// <https://webassembly.github.io/spec/js-api/#module>
#[dom_struct]
pub(crate) struct Module {
    reflector_: Reflector,
    #[no_trace]
    #[ignore_malloc_size_of = "Wasmtime's"]
    module: wasm::Module,
}

impl Module {
    pub(crate) fn new(
        cx: &mut JSContext,
        global: &GlobalScope,
        proto: Option<HandleObject>,
        module: wasm::Module,
    ) -> DomRoot<Module> {
        reflect_dom_object_with_proto(
            cx,
            Box::new(Module {
                reflector_: Reflector::new(),
                module,
            }),
            global,
            proto,
        )
    }

    pub(crate) fn compiled(&self) -> &wasm::Module {
        &self.module
    }
}

/// Compiles the bytes of a buffer source, if the page's policy allows it. A `CompileError` is
/// pending if it does not, or if the bytes are no module.
pub(crate) fn compile(
    cx: &mut JSContext,
    global: &GlobalScope,
    bytes: &ArrayBufferViewOrArrayBuffer,
) -> Fallible<wasm::Module> {
    // Copied first: what is compiled is what the buffer held at the call.
    let bytes = get_buffer_source_copy(bytes.into());
    let allowed = global.call_on_csp_list(|list| list.is_wasm_evaluation_allowed(cx, global));
    if !allowed {
        wasm::throw_compile_error(cx, "the content security policy does not allow WebAssembly");
        return Err(Error::JSFailed);
    }
    wasm::compile(cx, &bytes).map_err(|()| Error::JSFailed)
}

fn kind(kind: wasm::Kind) -> ImportExportKind {
    match kind {
        wasm::Kind::Function => ImportExportKind::Function,
        wasm::Kind::Table => ImportExportKind::Table,
        wasm::Kind::Memory => ImportExportKind::Memory,
        wasm::Kind::Global => ImportExportKind::Global,
        wasm::Kind::Tag => ImportExportKind::Tag,
    }
}

impl ModuleMethods<crate::DomTypeHolder> for Module {
    /// <https://webassembly.github.io/spec/js-api/#dom-module-module>
    fn Constructor(
        cx: &mut JSContext,
        global: &GlobalScope,
        proto: Option<HandleObject>,
        bytes: ArrayBufferViewOrArrayBuffer,
    ) -> Fallible<DomRoot<Module>> {
        let module = compile(cx, global, &bytes)?;
        Ok(Module::new(cx, global, proto, module))
    }

    /// <https://webassembly.github.io/spec/js-api/#dom-module-exports>
    fn Exports(_: &GlobalScope, module_object: &Module) -> Vec<ModuleExportDescriptor> {
        module_object
            .module
            .exports()
            .into_iter()
            .map(|(name, export_kind)| ModuleExportDescriptor {
                name: USVString(name),
                kind: kind(export_kind),
            })
            .collect()
    }

    /// <https://webassembly.github.io/spec/js-api/#dom-module-imports>
    fn Imports(_: &GlobalScope, module_object: &Module) -> Vec<ModuleImportDescriptor> {
        module_object
            .module
            .imports()
            .into_iter()
            .map(|(module, name, import_kind)| ModuleImportDescriptor {
                module: USVString(module),
                name: USVString(name),
                kind: kind(import_kind),
            })
            .collect()
    }

    /// <https://webassembly.github.io/spec/js-api/#dom-module-customsections>
    fn CustomSections(
        cx: &mut JSContext,
        _: &GlobalScope,
        module_object: &Module,
        section_name: DOMString,
        mut rval: MutableHandleObject,
    ) {
        rval.set(
            module_object
                .module
                .custom_sections_array(cx, &section_name.str()),
        );
    }
}
