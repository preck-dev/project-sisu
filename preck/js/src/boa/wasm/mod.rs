// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `js::wasm`: WebAssembly on Wasmtime's interpreter, Pulley, for script that runs on Boa
//! (`docs/design/boa-swap/milestone-8.md`). SpiderMonkey has its own, so nothing here has a
//! counterpart under the feature `spidermonkey`.
//!
//! This module is all that knows Wasmtime. `script` has the WebIDL interfaces and calls it. A
//! call that crosses between the two engines, and all the `unsafe` that needs, is in `bridge`.
//!
//! Functions that take a `JSContext` leave an exception pending on it when they give `Err(())`.

mod bridge;
mod compile;
mod cost;
mod limits;
mod sections;

use std::sync::{Arc, OnceLock};

use boa_engine::object::builtins::{JsArray, JsArrayBuffer, JsPromise};
use boa_engine::{
    Context, JsError, JsNativeError, JsObject, JsResult, JsString, JsValue, NativeFunction,
};
use boa_gc::{Finalize, Trace};
pub use bridge::{
    ValueKind, Wrap, WrapException, bind, exception_bind, exception_get_arg, exception_is,
    exception_new, global_get, global_new, global_set, js_tag, memory_buffer, memory_fixed_buffer,
    memory_grow, memory_new, memory_resizable_buffer, memory_size, set_wrapper, table_get,
    table_grow, table_length, table_new, table_set, tag_new,
};
pub use compile::{Owner, Refusal, compile, compile_for, compile_off_thread, throw_refusal};
pub use limits::{MODULE_BYTES, in_use};
use wasmparser::{Operator, Parser, Payload, Validator};
use wasmtime::{Collector, Config, Engine, ExternType, OptLevel, WasmFeatures};

use super::context::JSContext;
use super::dom::interface::{Attributes, InterfaceObjects, define_to_string_tag, define_value};
use super::dom::{ContextAccess, world_interface_object};
use super::jsapi::JSObject;
use super::object::{object_from_raw, object_to_raw};

static ENGINE: OnceLock<Engine> = OnceLock::new();

/// What a module may use. `v128` cannot cross into script. `GC_TYPES` is what `externref` needs:
/// it is not the garbage collection proposal (`GC`), which stays off.
const FEATURES_ON: WasmFeatures = WasmFeatures::FLOATS
    .union(WasmFeatures::MUTABLE_GLOBAL)
    .union(WasmFeatures::SIGN_EXTENSION)
    .union(WasmFeatures::SATURATING_FLOAT_TO_INT)
    .union(WasmFeatures::MULTI_VALUE)
    .union(WasmFeatures::BULK_MEMORY)
    .union(WasmFeatures::BULK_MEMORY_OPT)
    .union(WasmFeatures::REFERENCE_TYPES)
    .union(WasmFeatures::GC_TYPES)
    .union(WasmFeatures::EXCEPTIONS)
    .union(WasmFeatures::FUNCTION_REFERENCES)
    .union(WasmFeatures::CALL_INDIRECT_OVERLONG)
    .union(WasmFeatures::MULTI_MEMORY)
    .union(WasmFeatures::TAIL_CALL)
    .union(WasmFeatures::EXTENDED_CONST)
    .union(WasmFeatures::SIMD)
    .union(WasmFeatures::RELAXED_SIMD);

/// What a module may not use.
const FEATURES_OFF: WasmFeatures = WasmFeatures::GC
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

/// The engine of the process: Pulley, whose code is data, so that nothing is made executable.
fn engine() -> &'static Engine {
    ENGINE.get_or_init(|| {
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
        config.gc_heap_reservation(limits::REFERENCE_HEAP);
        config.gc_heap_may_move(false);
        config.gc_heap_guard_size(0);
        config.gc_heap_reservation_for_growth(0);
        // With Cranelift's optimisations one body of the largest size, or a module of many
        // functions, takes over a second.
        config.cranelift_opt_level(OptLevel::None);
        // Every feature is named, on or off: Wasmtime turns on by default more than its
        // switches suggest, and the set changes between versions.
        config.wasm_features(FEATURES_ON, true);
        config.wasm_features(FEATURES_OFF, false);
        // Not among `WasmFeatures`. It reads hints for the compiler from a custom section.
        config.wasm_branch_hinting(false);
        Engine::new(&config).expect("the engine's configuration is valid")
    })
}

/// Makes every running call of Wasm look at its thread's interrupt flag. Called by
/// `ThreadSafeJSContext::request_interrupt_callback` after it has set the flag; any thread may.
pub(crate) fn interrupt() {
    // With no engine yet nothing runs, and a call that starts later looks at the flag itself.
    if let Some(engine) = ENGINE.get() {
        engine.increment_epoch();
    }
}

/// A compiled module. It can be cloned cheaply.
#[derive(Clone)]
pub struct Module {
    inner: wasmtime::Module,
    sections: Arc<sections::Sections>,
}

/// The kind of an import or export, as `WebAssembly.Module.imports` names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    /// A function.
    Function,
    /// A table.
    Table,
    /// A memory.
    Memory,
    /// A global.
    Global,
    /// A tag.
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

impl Module {
    /// The imports, in the module's order: module, name, kind.
    #[must_use]
    pub fn imports(&self) -> Vec<(String, String, Kind)> {
        self.inner
            .imports()
            .map(|import| {
                (
                    import.module().to_owned(),
                    import.name().to_owned(),
                    Kind::of(&import.ty()),
                )
            })
            .collect()
    }

    /// The exports, in the module's order: name, kind.
    #[must_use]
    pub fn exports(&self) -> Vec<(String, Kind)> {
        self.inner
            .exports()
            .map(|export| (export.name().to_owned(), Kind::of(&export.ty())))
            .collect()
    }

    /// An array with one `ArrayBuffer` for each custom section that has the name `name`, with a
    /// copy of its bytes.
    ///
    /// # Panics
    /// If a buffer of the size of a section of the module cannot be made.
    #[must_use]
    pub fn custom_sections_array(&self, cx: &mut JSContext, name: &str) -> *mut JSObject {
        let ctx = cx.boa_context();
        let buffers: Vec<JsValue> = self
            .sections
            .custom
            .iter()
            .filter(|(section, _)| section == name)
            .map(|(_, bytes)| {
                let buffer =
                    JsArrayBuffer::new(bytes.len(), ctx).expect("a buffer smaller than the module");
                buffer
                    .data_mut()
                    .expect("a new buffer is not detached")
                    .copy_from_slice(bytes);
                buffer.into()
            })
            .collect();
        object_to_raw(&JsArray::from_iter(buffers, ctx).into())
    }
}

/// The most targets that Cranelift translates of one `br_table`: `MAX_BR_TABLE_TARGETS` of
/// `wasmtime-internal-cranelift`, which `preck-js` does not depend on. Look at it again when the
/// version of `wasmtime` moves.
const BR_TABLE_TARGETS: u32 = 65_520;

/// `WebAssembly.validate`. A module over [`MODULE_BYTES`] is answered like any other: the cap is
/// a limit of [`compile`], not of what a module is.
#[must_use]
pub fn validate(bytes: &[u8]) -> bool {
    // Not `wasmtime::Module::validate`: it reads the module with a parser that has every
    // feature on, so it accepts compact imports, which compiling refuses.
    Validator::new_with_features(FEATURES_ON)
        .validate_all(bytes)
        .is_ok() &&
        !wasmtime_refuses(bytes)
}

/// What Wasmtime refuses to compile in a module that wasmparser accepts. `bytes` have been
/// validated.
fn wasmtime_refuses(bytes: &[u8]) -> bool {
    Parser::new(0)
        .parse_all(bytes)
        .any(|payload| match payload.expect("a valid module") {
            // `wasmtime-environ` takes these two names for interface types.
            Payload::CustomSection(section) => {
                matches!(section.name(), "webidl-bindings" | "wasm-interface-types")
            },
            Payload::CodeSectionEntry(body) => body
                .get_operators_reader()
                .expect("a valid body")
                .into_iter()
                .any(|operator| {
                    matches!(
                        operator.expect("a valid operator"),
                        Operator::BrTable { targets } if targets.len() > BR_TABLE_TARGETS
                    )
                }),
            _ => false,
        })
}

/// Compiles a module on the thread that asks: only the threads of [`compile`](self::compile)
/// do.
fn build(bytes: &[u8]) -> Result<Module, Refusal> {
    cost::check(bytes)?;
    // `from_binary`, not `new`: `new` would read the text format too, where it is built in.
    match wasmtime::Module::from_binary(engine(), bytes) {
        Ok(inner) => Ok(Module {
            inner,
            sections: Arc::new(sections::read(bytes)),
        }),
        Err(error) => Err(Refusal::Invalid(format!("{error:#}"))),
    }
}

/// Leaves a `WebAssembly.CompileError` with `message` pending.
pub fn throw_compile_error(cx: &mut JSContext, message: &str) {
    let ctx = cx.boa_context();
    let error = bridge::State::of(ctx).error(bridge::ErrorKind::Compile, message, ctx);
    cx.set_pending(error);
}

/// Instantiates `module` with the imports read from `imports`, and gives the object of the
/// exports.
///
/// # Errors
/// If an import is missing or of the wrong kind, if the start function fails, or if reading the
/// imports throws.
#[expect(
    clippy::result_unit_err,
    reason = "the exception is pending on the context"
)]
pub fn instantiate(
    cx: &mut JSContext,
    module: &Module,
    imports: Option<*mut JSObject>,
) -> Result<*mut JSObject, ()> {
    let imports = imports.and_then(|object| {
        // SAFETY: the pointer is one that the caller holds rooted, as for any `JSObject`.
        std::ptr::NonNull::new(object).map(|object| unsafe { object_from_raw(object) })
    });
    let ctx = cx.boa_context();
    match bridge::instantiate(module, imports, ctx) {
        Ok(exports) => Ok(object_to_raw(&exports)),
        Err(error) => {
            cx.set_pending(error);
            Err(())
        },
    }
}

/// Where `instantiate(bytes, …)` finds the module once it is compiled.
pub type Compiled = Arc<OnceLock<Module>>;

/// The promise of `instantiate(bytes, imports)`: when `compiled` is resolved, the imports are
/// read, the module in `module` is instantiated, and `then` is given the exports object; what it
/// gives is what the promise is resolved with. If `compiled` is rejected, so is this one.
///
/// # Errors
/// If `compiled` cannot be listened to.
#[expect(
    clippy::result_unit_err,
    reason = "the exception is pending on the context"
)]
pub fn instantiate_after(
    cx: &mut JSContext,
    compiled: *mut JSObject,
    module: Compiled,
    imports: Option<*mut JSObject>,
    then: fn(&mut JSContext, &Module, *mut JSObject) -> Option<*mut JSObject>,
) -> Result<*mut JSObject, ()> {
    #[derive(Trace, Finalize)]
    struct Captures {
        #[unsafe_ignore_trace]
        module: Compiled,
        imports: Option<JsObject>,
        #[unsafe_ignore_trace]
        then: fn(&mut JSContext, &Module, *mut JSObject) -> Option<*mut JSObject>,
    }

    fn job(
        _: &JsValue,
        _: &[JsValue],
        captures: &Captures,
        context: &mut Context,
    ) -> JsResult<JsValue> {
        let imports = captures.imports.as_ref().map(object_to_raw);
        let module = captures
            .module
            .get()
            .expect("the module is there before the promise is resolved");
        let result = super::context::in_native_function(context, |cx| {
            let exports = instantiate(cx, module, imports)?;
            (captures.then)(cx, module, exports).ok_or(())
        })?;
        match result {
            // SAFETY: `then` has just made the object, and nothing has collected since.
            Ok(object) => std::ptr::NonNull::new(object)
                .map(|object| JsValue::from(unsafe { object_from_raw(object) }))
                .ok_or_else(|| JsNativeError::error().into()),
            // `in_native_function` gives the pending exception as its own error.
            Err(()) => Err(JsNativeError::error()
                .with_message("WebAssembly instantiation failed")
                .into()),
        }
    }

    let compiled = std::ptr::NonNull::new(compiled)
        // SAFETY: the pointer is one that the caller holds rooted.
        .map(|object| unsafe { object_from_raw(object) })
        .and_then(|object| JsPromise::from_object(object).ok())
        .expect("a promise");
    let captures = Captures {
        module,
        imports: imports
            .and_then(std::ptr::NonNull::new)
            // SAFETY: the pointer is one that the caller holds rooted.
            .map(|object| unsafe { object_from_raw(object) }),
        then,
    };
    let ctx = cx.boa_context();
    let queued = (|| -> Result<JsObject, JsError> {
        let function = boa_engine::object::FunctionObjectBuilder::new(
            ctx.realm(),
            NativeFunction::from_copy_closure_with_captures(job, captures),
        )
        .build();
        Ok(compiled.then(Some(function), None, ctx)?.into())
    })();
    match queued {
        Ok(promise) => Ok(object_to_raw(&promise)),
        Err(error) => {
            cx.set_pending(error);
            Err(())
        },
    }
}

/// Defines `CompileError`, `LinkError` and `RuntimeError` on the `WebAssembly` namespace object, and gives
/// the object the prototype that WebIDL asks: `Object.prototype`, not the empty object of its own that
/// `create_namespace_object` makes for `console`. The generated glue calls it when it makes the namespace,
/// before any script of the realm runs.
///
/// # Panics
/// If the namespace object cannot have the properties.
pub fn define_namespace_errors(cx: &mut JSContext, constructor_id: u16) {
    let namespace =
        world_interface_object(cx, constructor_id).expect("the namespace object has been made");
    let object_prototype = cx
        .boa_context()
        .intrinsics()
        .constructors()
        .object()
        .prototype();
    namespace.set_prototype(Some(object_prototype));
    let state = bridge::State::of(cx.boa_context());
    for (name, constructor) in state.error_constructors() {
        define_value(
            cx,
            &namespace,
            name,
            constructor,
            Attributes {
                enumerable: false,
                configurable: true,
                writable: true,
            },
        );
    }
}

/// `[LegacyNamespace]`: the interface object of `name`, which `create_interface` has made a
/// property of the global, becomes one of the namespace object in its place, and the class string
/// of the interface is `Namespace.Name`. The generated glue calls it right after, before any
/// script of the realm runs.
///
/// # Panics
/// If the property cannot be moved.
pub fn define_in_namespace(
    cx: &mut JSContext,
    global: *mut JSObject,
    namespace: *mut JSObject,
    namespace_name: &str,
    objects: &InterfaceObjects,
    name: &str,
) {
    let object = |pointer| {
        let pointer = std::ptr::NonNull::new(pointer).expect("an object, not null");
        // SAFETY: the glue holds both objects rooted.
        unsafe { object_from_raw(pointer) }
    };
    let (global, namespace) = (object(global), object(namespace));
    let interface = objects
        .interface
        .clone()
        .expect("an interface in a namespace has an interface object");
    global
        .delete_property_or_throw(key(name), cx.boa_context())
        .expect("the property of the global is configurable");
    define_value(
        cx,
        &namespace,
        name,
        interface,
        Attributes {
            enumerable: false,
            configurable: true,
            writable: true,
        },
    );
    define_to_string_tag(cx, &objects.prototype, &format!("{namespace_name}.{name}"));
}

/// The name of a property of an import object.
fn key(name: &str) -> JsString {
    JsString::from(name)
}

#[cfg(test)]
mod tests {
    use super::{FEATURES_OFF, FEATURES_ON, WasmFeatures};

    #[test]
    fn every_feature_is_on_or_off() {
        assert_eq!(FEATURES_ON.union(FEATURES_OFF), WasmFeatures::all());
        assert!(FEATURES_ON.intersection(FEATURES_OFF).is_empty());
    }
}
