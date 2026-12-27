// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The settings of the engine, the compile, and what the asker checks before it loads.

use sha2::{Digest, Sha256};
use wasmparser::{ExternalKind, Parser, Payload, TypeRef};
use wasmtime::{Collector, Config, Engine, ExternType, Module, Precompiled, WasmFeatures};

use crate::ARTIFACT_BYTES;
#[cfg(feature = "compile")]
use crate::Reply;

/// The longest message of [`Reply::Invalid`](crate::Reply::Invalid), in bytes.
#[cfg(feature = "compile")]
const MESSAGE_BYTES: usize = 1024;

/// Bytes of the heap of references of a store. It is a setting of the engine, so it is here.
pub const REFERENCE_HEAP: u64 = 16 << 20;

/// What a module may use. `v128` cannot cross into script. `GC_TYPES` is what `externref` needs:
/// it is not the garbage collection proposal (`GC`), which stays off.
pub const FEATURES_ON: WasmFeatures = WasmFeatures::FLOATS
    .union(WasmFeatures::MUTABLE_GLOBAL)
    .union(WasmFeatures::SIGN_EXTENSION)
    .union(WasmFeatures::SATURATING_FLOAT_TO_INT)
    .union(WasmFeatures::MULTI_VALUE)
    .union(WasmFeatures::BULK_MEMORY)
    .union(WasmFeatures::BULK_MEMORY_OPT)
    .union(WasmFeatures::REFERENCE_TYPES)
    .union(WasmFeatures::GC_TYPES)
    .union(WasmFeatures::FUNCTION_REFERENCES)
    .union(WasmFeatures::CALL_INDIRECT_OVERLONG)
    .union(WasmFeatures::MULTI_MEMORY)
    .union(WasmFeatures::TAIL_CALL)
    .union(WasmFeatures::EXTENDED_CONST)
    .union(WasmFeatures::SIMD)
    .union(WasmFeatures::RELAXED_SIMD);

/// What a module may not use.
const FEATURES_OFF: WasmFeatures = WasmFeatures::GC
    .union(WasmFeatures::EXCEPTIONS)
    .union(WasmFeatures::LEGACY_EXCEPTIONS)
    .union(WasmFeatures::THREADS)
    .union(WasmFeatures::SHARED_EVERYTHING_THREADS)
    .union(WasmFeatures::STACK_SWITCHING)
    .union(WasmFeatures::MEMORY64)
    .union(WasmFeatures::CUSTOM_PAGE_SIZES)
    .union(WasmFeatures::MEMORY_CONTROL)
    .union(WasmFeatures::WIDE_ARITHMETIC)
    .union(WasmFeatures::CUSTOM_DESCRIPTORS)
    .union(WasmFeatures::COMPACT_IMPORTS)
    .union(WasmFeatures::COMPONENT_MODEL)
    .union(WasmFeatures::CM_VALUES)
    .union(WasmFeatures::CM_NESTED_NAMES)
    .union(WasmFeatures::CM_ASYNC)
    .union(WasmFeatures::CM_ASYNC_STACKFUL)
    .union(WasmFeatures::CM_MORE_ASYNC_BUILTINS)
    .union(WasmFeatures::CM_THREADING)
    .union(WasmFeatures::CM_ERROR_CONTEXT)
    .union(WasmFeatures::CM_FIXED_LENGTH_LISTS)
    .union(WasmFeatures::CM_GC)
    .union(WasmFeatures::CM_MAP)
    .union(WasmFeatures::CM64)
    .union(WasmFeatures::CM_IMPLEMENTS)
    .union(WasmFeatures::CM_CANON_NAMES);

/// The settings of both engines: Pulley, whose code is data, so that nothing is made
/// executable. Wasmtime refuses to load code that was compiled with other settings.
///
/// # Panics
/// If Wasmtime was built without Pulley.
#[must_use]
pub fn config() -> Config {
    let mut config = Config::new();
    let pulley = if cfg!(target_pointer_width = "64") {
        "pulley64"
    } else {
        "pulley32"
    };
    config.target(pulley).expect("Pulley is built in");
    // Pulley checks its bounds itself. Without this Wasmtime installs signal handlers.
    config.signals_based_traps(false);
    config.epoch_interruption(true);
    // A memory never moves, so a buffer over one never points at memory that went.
    config.memory_reservation(1 << 32);
    config.memory_may_move(false);
    config.memory_guard_size(0);
    config.max_wasm_stack(512 * 1024);
    // The heap of references, one for each store. It never moves, so it cannot grow over
    // its reservation.
    config.collector(Collector::DeferredReferenceCounting);
    config.gc_heap_reservation(REFERENCE_HEAP);
    config.gc_heap_may_move(false);
    config.gc_heap_guard_size(0);
    config.gc_heap_reservation_for_growth(0);
    // With Cranelift's optimisations one body of the largest size, or a module of many
    // functions, takes over a second.
    #[cfg(feature = "compile")]
    config.cranelift_opt_level(wasmtime::OptLevel::None);
    // Every feature is named, on or off: Wasmtime turns on by default more than its
    // switches suggest, and the set changes between versions.
    config.wasm_features(FEATURES_ON, true);
    config.wasm_features(FEATURES_OFF, false);
    // Not among `WasmFeatures`. It reads hints for the compiler from a custom section.
    config.wasm_branch_hinting(false);
    config
}

/// Compiles `bytes`. `None` if the code is over [`ARTIFACT_BYTES`]: it is then not to be sent,
/// as the asker would take all of it in before it could refuse it.
#[cfg(feature = "compile")]
#[must_use]
pub fn compile(engine: &Engine, bytes: &[u8]) -> Option<Reply> {
    compile_within(engine, bytes, ARTIFACT_BYTES)
}

#[cfg(feature = "compile")]
fn compile_within(engine: &Engine, bytes: &[u8], most: usize) -> Option<Reply> {
    Some(match engine.precompile_module(bytes) {
        Ok(artifact) if artifact.len() > most => return None,
        Ok(artifact) => Reply::Compiled {
            of: Sha256::digest(bytes).into(),
            artifact,
        },
        Err(error) => {
            let mut message = format!("{error:#}");
            let mut end = message.len().min(MESSAGE_BYTES);
            while !message.is_char_boundary(end) {
                end -= 1;
            }
            message.truncate(end);
            Reply::Invalid(message)
        },
    })
}

/// The module in a compiler's reply to `bytes`, which the asker has validated.
///
/// The reply must come from a compiler that was given `bytes` and nothing else, and that no
/// other process can reach: its code is run as it is.
///
/// # Errors
/// If the reply is not the code of `bytes` for this engine.
pub fn load(
    engine: &Engine,
    bytes: &[u8],
    of: [u8; 32],
    artifact: &[u8],
) -> Result<Module, String> {
    if of != <[u8; 32]>::from(Sha256::digest(bytes)) {
        return Err("the code is that of another module".to_owned());
    }
    if artifact.len() > ARTIFACT_BYTES {
        return Err("the compiled code is too large".to_owned());
    }
    if Engine::detect_precompiled(artifact) != Some(Precompiled::Module) {
        return Err("what came back is no compiled module".to_owned());
    }
    // SAFETY: the artifact is from a compiler that only the asker's own bytes have reached,
    // which the caller holds to (see above).
    #[expect(unsafe_code)]
    let module =
        unsafe { Module::deserialize(engine, artifact) }.map_err(|error| format!("{error:#}"))?;
    let (imports, exports) = names(bytes)?;
    let loaded_imports = module.imports().map(|import| {
        (
            import.module().to_owned(),
            import.name().to_owned(),
            Kind::of(&import.ty()),
        )
    });
    let loaded_exports = module
        .exports()
        .map(|export| (export.name().to_owned(), Kind::of(&export.ty())));
    if !loaded_imports.eq(imports) || !loaded_exports.eq(exports) {
        return Err("the code does not have the module's imports and exports".to_owned());
    }
    Ok(module)
}

#[derive(Debug, Eq, PartialEq)]
enum Kind {
    Function,
    Table,
    Memory,
    Global,
    Tag,
}

impl Kind {
    fn of(ty: &ExternType) -> Kind {
        match ty {
            ExternType::Func(_) => Kind::Function,
            ExternType::Table(_) => Kind::Table,
            ExternType::Memory(_) => Kind::Memory,
            ExternType::Global(_) => Kind::Global,
            ExternType::Tag(_) => Kind::Tag,
        }
    }
}

type Imports = Vec<(String, String, Kind)>;
type Exports = Vec<(String, Kind)>;

/// The imports and exports of a module, read from its bytes.
fn names(bytes: &[u8]) -> Result<(Imports, Exports), String> {
    let (mut imports, mut exports) = (Vec::new(), Vec::new());
    for payload in Parser::new(0).parse_all(bytes) {
        match payload.map_err(|error| error.to_string())? {
            Payload::ImportSection(section) => {
                for import in section.into_imports() {
                    let import = import.map_err(|error| error.to_string())?;
                    let kind = match import.ty {
                        TypeRef::Table(_) => Kind::Table,
                        TypeRef::Memory(_) => Kind::Memory,
                        TypeRef::Global(_) => Kind::Global,
                        TypeRef::Tag(_) => Kind::Tag,
                        _ => Kind::Function,
                    };
                    imports.push((import.module.to_owned(), import.name.to_owned(), kind));
                }
            },
            Payload::ExportSection(section) => {
                for export in section {
                    let export = export.map_err(|error| error.to_string())?;
                    let kind = match export.kind {
                        ExternalKind::Table => Kind::Table,
                        ExternalKind::Memory => Kind::Memory,
                        ExternalKind::Global => Kind::Global,
                        ExternalKind::Tag => Kind::Tag,
                        _ => Kind::Function,
                    };
                    exports.push((export.name.to_owned(), kind));
                }
            },
            _ => {},
        }
    }
    Ok((imports, exports))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_feature_is_on_or_off() {
        assert_eq!(FEATURES_ON.union(FEATURES_OFF), WasmFeatures::all());
        assert!(FEATURES_ON.intersection(FEATURES_OFF).is_empty());
    }

    #[cfg(feature = "compile")]
    mod compiling {
        use super::super::*;
        use crate::Reply;

        /// Imports `env.h` and exports a function with the one-letter name `name`, which
        /// returns `value`.
        fn module(name: u8, value: u8) -> Vec<u8> {
            [
                b"\0asm\x01\0\0\0".as_slice(),
                // The type `() -> i32`.
                &[1, 5, 1, 0x60, 0, 1, 0x7f],
                // The import `env.h`.
                &[2, 9, 1, 3, b'e', b'n', b'v', 1, b'h', 0, 0],
                &[3, 2, 1, 0],
                &[7, 5, 1, 1, name, 0, 1],
                &[10, 6, 1, 4, 0, 0x41, value, 0x0b],
            ]
            .concat()
        }

        fn engine(config: &Config) -> Engine {
            Engine::new(config).unwrap()
        }

        fn compiled(engine: &Engine, bytes: &[u8]) -> ([u8; 32], Vec<u8>) {
            match compile(engine, bytes).expect("small enough") {
                Reply::Compiled { of, artifact } => (of, artifact),
                Reply::Invalid(message) => panic!("{message}"),
            }
        }

        #[test]
        fn the_code_of_a_module_is_loaded() {
            let engine = engine(&config());
            let bytes = module(b'f', 42);
            let (of, artifact) = compiled(&engine, &bytes);
            load(&engine, &bytes, of, &artifact).unwrap();
        }

        #[test]
        fn what_is_no_module_is_invalid() {
            let engine = engine(&config());
            assert!(matches!(
                compile(&engine, b"\0asm"),
                Some(Reply::Invalid(_))
            ));
        }

        #[test]
        fn code_over_the_limit_is_not_sent() {
            let engine = engine(&config());
            let bytes = module(b'f', 42);
            let size = compiled(&engine, &bytes).1.len();
            assert!(compile_within(&engine, &bytes, size).is_some());
            assert!(compile_within(&engine, &bytes, size - 1).is_none());
        }

        #[test]
        fn the_code_of_another_module_is_refused() {
            let engine = engine(&config());
            // The same names, so that only the hash can tell them apart.
            let (of, artifact) = compiled(&engine, &module(b'f', 7));
            assert!(load(&engine, &module(b'f', 42), of, &artifact).is_err());
        }

        #[test]
        fn code_with_other_names_is_refused() {
            let engine = engine(&config());
            let bytes = module(b'f', 42);
            let (of, _) = compiled(&engine, &bytes);
            let (_, other) = compiled(&engine, &module(b'g', 42));
            assert!(load(&engine, &bytes, of, &other).is_err());
        }

        #[test]
        fn code_for_other_settings_or_no_code_is_refused() {
            let ours = engine(&config());
            let mut other = config();
            other.memory_guard_size(1 << 16);
            let bytes = module(b'f', 42);
            let (of, artifact) = compiled(&engine(&other), &bytes);
            assert!(load(&ours, &bytes, of, &artifact).is_err());
            assert!(load(&ours, &bytes, of, &bytes).is_err());
        }
    }
}
