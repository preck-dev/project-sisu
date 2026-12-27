// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The harness of the fuzz target `module` (`docs/design/boa-swap/fuzzing.md`): what happens to
//! the bytes of a page's module, and to a compiler's reply before it is loaded.
//!
//! The input is two modules. A compiled module is loaded only as the compiler made it: loading
//! runs what it is given (`preck-wasm-compiler`), so no changed code is ever loaded here. What is
//! changed is which code comes with which module, the hash, and what is no code at all.

use std::sync::LazyLock;

use boa_engine::{Context, Source};
use js::context::in_native_function;
use js::interop::object_to_pointer;
use js::wasm;
use preck_wasm_compiler::{FEATURES_ON, Reply, compile, config, load};
use wasmparser::{Parser, Payload, Validator};
use wasmtime::{Engine, ExternType, Module, Precompiled};

use crate::bytes::Bytes;
use crate::wasm_common::set_compiler;

static ENGINE: LazyLock<Engine> =
    LazyLock::new(|| Engine::new(&config()).expect("the settings are valid"));

/// Gives a function for every import, whatever its name.
const ANY_IMPORTS: &str = "new Proxy({}, { get: () => new Proxy({}, { get: () => () => {} }) })";

fn kind(ty: &ExternType) -> u8 {
    match ty {
        ExternType::Func(_) => 0,
        ExternType::Table(_) => 1,
        ExternType::Memory(_) => 2,
        ExternType::Global(_) => 3,
        ExternType::Tag(_) => 4,
    }
}

/// The imports and the exports, each with its name and kind.
type Names = (Vec<(String, String, u8)>, Vec<(String, u8)>);

/// The names and kinds of the imports and exports.
fn names(module: &Module) -> Names {
    (
        module
            .imports()
            .map(|import| {
                (
                    import.module().to_owned(),
                    import.name().to_owned(),
                    kind(&import.ty()),
                )
            })
            .collect(),
        module
            .exports()
            .map(|export| (export.name().to_owned(), kind(&export.ty())))
            .collect(),
    )
}

/// The hash and the code of `bytes`, if they are a module.
fn compiled(bytes: &[u8]) -> Option<([u8; 32], Vec<u8>)> {
    // As the browser does, what is no module is not given to a compiler.
    Validator::new_with_features(FEATURES_ON)
        .validate_all(bytes)
        .ok()?;
    let reply = compile(&ENGINE, bytes);
    match reply {
        Some(Reply::Compiled { of, artifact }) => Some((of, artifact)),
        Some(Reply::Invalid(message)) => {
            assert!(
                !wasm::validate(bytes),
                "`validate` accepts what does not compile: {message}"
            );
            None
        },
        None => None,
    }
}

fn has_a_start_function(bytes: &[u8]) -> bool {
    Parser::new(0)
        .parse_all(bytes)
        .any(|payload| matches!(payload, Ok(Payload::StartSection { .. })))
}

/// What the browser does with a module that a page gives it. A module with a start function is
/// not instantiated: it may run for ever.
fn as_a_page(bytes: &[u8]) {
    let mut context = Context::default();
    let imports = context
        .eval(Source::from_bytes(ANY_IMPORTS))
        .expect("our own script")
        .as_object()
        .expect("a proxy");
    // What is thrown is nothing of interest.
    let _ = in_native_function(&mut context, |cx| {
        let module = wasm::compile(cx, bytes)?;
        for (name, _) in module.exports() {
            let _ = module.custom_sections_array(cx, &name);
        }
        let _ = module.custom_sections_array(cx, "name");
        let _ = module.imports();
        if has_a_start_function(bytes) {
            return Ok(());
        }
        let imports = object_to_pointer(cx, &imports);
        wasm::instantiate(cx, &module, Some(imports)).map(drop)
    });
}

/// Runs one input: two bytes for the length of the first module, the first, the second.
pub fn run(data: &[u8]) {
    set_compiler();
    let mut bytes = Bytes(data);
    let length = usize::from(bytes.byte()) | usize::from(bytes.byte()) << 8;
    let first = bytes.take(length);
    let second = bytes.0;

    let _ = wasm::validate(first);
    if let Some((of, artifact)) = compiled(first) {
        let own = load(&ENGINE, first, of, &artifact).expect("the code of this module");

        let mut other_hash = of;
        other_hash[usize::from(second.first().copied().unwrap_or(0)) % 32] ^= 1;
        assert!(load(&ENGINE, first, other_hash, &artifact).is_err());
        // The same module with one more custom section has another hash.
        let longer = [first, &[0, 1, 0]].concat();
        assert!(load(&ENGINE, &longer, of, &artifact).is_err());
        // What is no compiled module is refused, whatever hash comes with it.
        if Engine::detect_precompiled(second) != Some(Precompiled::Module) {
            assert!(load(&ENGINE, first, of, second).is_err());
        }
        // Crossed replies: the code of the second module with the hash of the first.
        if let Some((_, others)) = compiled(second) &&
            let Ok(loaded) = load(&ENGINE, first, of, &others)
        {
            assert_eq!(names(&loaded), names(&own), "other names were let through");
        }
        as_a_page(first);
    }
    boa_gc::force_collect();
}
