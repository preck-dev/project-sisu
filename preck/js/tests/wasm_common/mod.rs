// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the tests of `js::wasm` share: small modules, written as bytes so that no parser of the
//! text format is needed, and a plain Boa context whose script can instantiate them.

// Each test file uses a part of this.
#![allow(dead_code)]

use boa_engine::{Context, JsArgs, JsResult, JsString, JsValue, NativeFunction, Source, js_string};
use js::context::in_native_function;
use js::interop::{object_to_pointer, pointer_to_object};
use js::wasm;

pub mod shapes;

pub const I32: u8 = 0x7f;
pub const I64: u8 = 0x7e;
pub const F32: u8 = 0x7d;
pub const F64: u8 = 0x7c;
pub const V128: u8 = 0x7b;

pub const UNREACHABLE: &[u8] = &[0x00];
/// `loop br 0 end`.
pub const FOREVER: &[u8] = &[0x03, 0x40, 0x0c, 0x00, 0x0b];

/// `call index`.
pub fn call(index: u8) -> Vec<u8> {
    vec![0x10, index]
}

/// `local.get index`.
pub fn get(index: u8) -> Vec<u8> {
    vec![0x20, index]
}

#[derive(Default)]
pub struct Builder {
    types: Vec<Vec<u8>>,
    imports: Vec<Vec<u8>>,
    /// Type, number of `i32` locals, body.
    functions: Vec<(usize, u32, Vec<u8>)>,
    /// The type of each tag that the module defines, and how many it imports.
    tags: Vec<usize>,
    imported_tags: usize,
    exports: Vec<Vec<u8>>,
    table: Option<u32>,
    memory: Option<u32>,
    start: Option<u8>,
    custom: Vec<(String, Vec<u8>)>,
}

/// An unsigned LEB128 number.
pub fn number(mut value: usize) -> Vec<u8> {
    let mut bytes = Vec::new();
    loop {
        let byte = (value & 0x7f) as u8;
        value >>= 7;
        if value == 0 {
            bytes.push(byte);
            return bytes;
        }
        bytes.push(byte | 0x80);
    }
}

fn name(text: &str) -> Vec<u8> {
    let mut bytes = number(text.len());
    bytes.extend_from_slice(text.as_bytes());
    bytes
}

fn vector(items: &[Vec<u8>]) -> Vec<u8> {
    let mut bytes = number(items.len());
    items.iter().for_each(|item| bytes.extend_from_slice(item));
    bytes
}

fn section(module: &mut Vec<u8>, id: u8, body: &[u8]) {
    module.push(id);
    module.extend(number(body.len()));
    module.extend_from_slice(body);
}

impl Builder {
    fn signature(&mut self, params: &[u8], results: &[u8]) -> usize {
        let mut ty = vec![0x60];
        ty.extend(number(params.len()));
        ty.extend_from_slice(params);
        ty.extend(number(results.len()));
        ty.extend_from_slice(results);
        // Each type once, as a toolchain writes it.
        if let Some(index) = self.types.iter().position(|other| *other == ty) {
            return index;
        }
        self.types.push(ty);
        self.types.len() - 1
    }

    /// Imports `env.name`. Every import comes before the first function.
    pub fn import(mut self, function: &str, params: &[u8], results: &[u8]) -> Self {
        let ty = self.signature(params, results);
        let mut import = name("env");
        import.extend(name(function));
        import.push(0x00);
        import.extend(number(ty));
        self.imports.push(import);
        self
    }

    /// Imports the tag `env.name` with `params`. Before the module's own tags.
    pub fn import_tag(mut self, tag: &str, params: &[u8]) -> Self {
        let ty = self.signature(params, &[]);
        let mut import = name("env");
        import.extend(name(tag));
        import.extend([0x04, 0x00]);
        import.extend(number(ty));
        self.imports.push(import);
        self.imported_tags += 1;
        self
    }

    /// A tag of the module's own with `params`.
    pub fn tag(mut self, params: &[u8]) -> Self {
        let ty = self.signature(params, &[]);
        self.tags.push(ty);
        self
    }

    /// Exports the tag `index` as `export`.
    pub fn export_tag(mut self, export: &str, index: u8) -> Self {
        let mut entry = name(export);
        entry.extend([0x04, index]);
        self.exports.push(entry);
        self
    }

    /// A function with no locals, exported as `export`.
    pub fn function(self, export: &str, params: &[u8], results: &[u8], body: &[u8]) -> Self {
        self.function_with_locals(export, params, results, 0, body)
    }

    pub fn function_with_locals(
        mut self,
        export: &str,
        params: &[u8],
        results: &[u8],
        locals: u32,
        body: &[u8],
    ) -> Self {
        let ty = self.signature(params, results);
        let index = self.imports.len() - self.imported_tags + self.functions.len();
        self.functions.push((ty, locals, body.to_vec()));
        let mut entry = name(export);
        entry.push(0x00);
        entry.extend(number(index));
        self.exports.push(entry);
        self
    }

    /// Exports the function `index`, which may be an import, as `export`.
    pub fn export(mut self, export: &str, index: u8) -> Self {
        let mut entry = name(export);
        entry.push(0x00);
        entry.push(index);
        self.exports.push(entry);
        self
    }

    /// A table of functions with `elements` elements.
    pub fn table(mut self, elements: u32) -> Self {
        self.table = Some(elements);
        self
    }

    /// A memory of `pages` pages of 64 KiB.
    pub fn memory(mut self, pages: u32) -> Self {
        self.memory = Some(pages);
        self
    }

    pub fn start(mut self, index: u8) -> Self {
        self.start = Some(index);
        self
    }

    pub fn custom(mut self, section: &str, bytes: &[u8]) -> Self {
        self.custom.push((section.to_owned(), bytes.to_vec()));
        self
    }

    pub fn build(&self) -> Vec<u8> {
        let mut module = b"\0asm\x01\0\0\0".to_vec();
        section(&mut module, 1, &vector(&self.types));
        section(&mut module, 2, &vector(&self.imports));
        let types: Vec<Vec<u8>> = self
            .functions
            .iter()
            .map(|(ty, _, _)| number(*ty))
            .collect();
        section(&mut module, 3, &vector(&types));
        if let Some(elements) = self.table {
            let mut table = vec![0x01, 0x70, 0x00];
            table.extend(number(elements as usize));
            section(&mut module, 4, &table);
        }
        if let Some(pages) = self.memory {
            let mut memory = vec![0x01, 0x00];
            memory.extend(number(pages as usize));
            section(&mut module, 5, &memory);
        }
        if !self.tags.is_empty() {
            let tags: Vec<Vec<u8>> = self
                .tags
                .iter()
                .map(|ty| [vec![0x00], number(*ty)].concat())
                .collect();
            section(&mut module, 13, &vector(&tags));
        }
        section(&mut module, 7, &vector(&self.exports));
        if let Some(index) = self.start {
            section(&mut module, 8, &[index]);
        }
        let bodies: Vec<Vec<u8>> = self
            .functions
            .iter()
            .map(|(_, locals, body)| {
                let declared = if *locals == 0 {
                    vec![0x00]
                } else {
                    let mut declared = vec![0x01];
                    declared.extend(number(*locals as usize));
                    declared.push(I32);
                    declared
                };
                let mut code = number(declared.len() + body.len() + 1);
                code.extend(declared);
                code.extend_from_slice(body);
                code.push(0x0b); // `end`.
                code
            })
            .collect();
        section(&mut module, 10, &vector(&bodies));
        for (custom, bytes) in &self.custom {
            let mut body = name(custom);
            body.extend_from_slice(bytes);
            section(&mut module, 0, &body);
        }
        module
    }
}

/// `instantiate(bytes, imports)` of the test's script: the exports object.
fn instantiate(_: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let list = args
        .get_or_undefined(0)
        .as_object()
        .expect("an array of bytes");
    let length = list
        .get(js_string!("length"), context)?
        .to_length(context)?;
    let bytes = (0..length)
        .map(|index| Ok(list.get(index, context)?.to_i32(context)? as u8))
        .collect::<JsResult<Vec<u8>>>()?;
    let imports = args.get_or_undefined(1).as_object();
    let exports = in_native_function(context, |cx| {
        let imports = imports.as_ref().map(|object| object_to_pointer(cx, object));
        let module = wasm::compile(cx, &bytes)?;
        wasm::instantiate(cx, &module, imports)
    })?;
    let exports = exports.expect("an error is pending, and was returned above");
    let exports = std::ptr::NonNull::new(exports).expect("an object");
    // SAFETY: the object was made just now, and nothing has run since.
    Ok(unsafe { pointer_to_object(exports) }.into())
}

/// Gives the current realm of `context` the function `instantiate`.
pub fn set_up(context: &mut Context) {
    context
        .register_global_builtin_callable(
            js_string!("instantiate"),
            2,
            NativeFunction::from_fn_ptr(instantiate),
        )
        .expect("a new realm has no `instantiate`");
}

/// Declares a module as a global array of bytes.
pub fn declare(context: &mut Context, variable: &str, module: &Builder) {
    let bytes: Vec<String> = module.build().iter().map(u8::to_string).collect();
    eval(context, &format!("var {variable} = [{}];", bytes.join(",")));
}

pub fn context() -> Context {
    let mut context = Context::default();
    set_up(&mut context);
    context
}

pub fn run(context: &mut Context, script: &str) -> JsResult<JsValue> {
    context.eval(Source::from_bytes(script))
}

/// Runs `script` and gives its value as a string.
pub fn eval(context: &mut Context, script: &str) -> String {
    let value = run(context, script).unwrap_or_else(|error| panic!("{script}: {error}"));
    value
        .to_string(context)
        .map(|text: JsString| text.to_std_string_escaped())
        .expect("a value that is a string")
}
