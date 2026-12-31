// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Calls between Boa and Wasmtime, the one place where their rules meet
//! (`docs/design/boa-swap/milestone-8.md`, section 4).
//!
//! A host function of Wasmtime must be `Send + Sync`, and nothing of Boa's is. So a host
//! function holds only the number of its JavaScript function. The rest it finds in a stack of
//! the thread: each entry into Wasm pushes the pointer to Boa's context and the state of the
//! realm, whose store runs.
//!
//! The store is borrowed while Wasm runs. While a host function runs script, its `Caller` is
//! kept in the frame of the entry, and a call from that script back into Wasm goes through it.
//!
//! # The `unsafe`
//!
//! Two pointers are made from references and dereferenced later: the `Context` of an entry
//! ([`Frame::context`]) and the `Caller` of a host function ([`Frame::caller`]). The rule for
//! both: the reference that a pointer was made from is not used while the pointer is. And no two
//! references are made of one `Caller`: [`State::with_store`] takes it out of its frame while it
//! is in use.
//!
//! [`export_object`] reads two words of a function's `VMFuncRef`, and `objects` makes buffers over
//! a memory; each says why that is sound.

mod exceptions;
mod objects;
mod values;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::c_void;
use std::ptr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use boa_engine::error::RuntimeLimitError;
use boa_engine::object::FunctionObjectBuilder;
use boa_engine::object::builtins::JsWeakMap;
use boa_engine::vm::RuntimeLimits;
use boa_engine::{
    Context, JsArgs, JsBigInt, JsData, JsError, JsNativeError, JsObject, JsResult, JsString,
    JsValue, NativeFunction, Source,
};
use boa_gc::{Finalize, Gc, GcRefCell, Trace, WeakGc};
pub use exceptions::{
    exception_bind, exception_get_arg, exception_is, exception_new, js_tag, tag_new,
};
pub use objects::*;
use wasmtime::{
    AsContext, AsContextMut, Caller, Extern, ExternType, Func, FuncType, GcHeapOutOfMemory,
    GlobalType, HeapType, Instance, Mutability, RootScope, Store, StoreContextMut, ThrownException,
    Trap, UpdateDeadline, Val, ValType,
};

use self::objects::{Buffer, Item, type_error};
use self::values::{Crossing, Externals, to_crossing};
use super::limits::{Limits, met};
use super::{Kind, Module, engine, key};
use crate::boa::context::JSContext;
use crate::boa::dom::ContextAccess;
use crate::boa::object::object_to_raw;

/// How many calls into Wasm may run inside each other. Boa's limit counts the frames of script,
/// not the native stack that an entry into Wasmtime uses.
const DEPTH_LIMIT: usize = 256;

/// No entry is made with less of the thread's stack left than this.
const STACK_LEFT: usize = 512 * 1024;

/// How many realms of `context` have a store. For tests.
#[must_use]
pub fn stores(cx: &mut JSContext) -> usize {
    cx.boa_context().get_data::<States>().map_or(0, |states| {
        states.0.borrow().iter().filter_map(WeakGc::upgrade).count()
    })
}

/// The names of the three error types, in the order of [`ErrorKind`].
const ERRORS: [&str; 3] = ["CompileError", "LinkError", "RuntimeError"];

#[derive(Clone, Copy)]
pub(super) enum ErrorKind {
    Compile,
    Link,
    Runtime,
}

/// Makes the error types, and takes the two intrinsics that the bridge uses, before script of
/// the realm can have changed them. An error type is called with and without `new`, as
/// JavaScript's own `TypeError` is. It is called with [`error_prototype`], for a `new.target`
/// whose `prototype` is no object.
const PRELUDE: &str = r#"(fallback => {
    const construct = Reflect.construct, setPrototypeOf = Object.setPrototypeOf,
        create = Object.create, defineProperty = Object.defineProperty, Base = Error,
        object = Object;
    const errorType = (name, kind) => {
        const type = { [name]: function (message) {
            const target = new.target ?? type;
            let prototype = target.prototype;
            if (object(prototype) !== prototype) prototype = fallback(target, kind);
            const error = construct(Base, arguments, type);
            setPrototypeOf(error, prototype);
            return error;
        } }[name];
        setPrototypeOf(type, Base);
        const prototype = create(Base.prototype, {
            constructor: { value: type, writable: true, configurable: true },
            name: { value: name, writable: true, configurable: true },
            message: { value: "", writable: true, configurable: true },
        });
        defineProperty(type, "prototype", { value: prototype, writable: false });
        return type;
    };
    return [errorType("CompileError", 0), errorType("LinkError", 1), errorType("RuntimeError", 2),
        values => [...values], Object.freeze];
})"#;

/// The prototype of an error type in the realm of `new_target` (`GetFunctionRealm`): what
/// `(new_target, kind)` gives the prelude, `kind` as in [`ERRORS`].
fn error_prototype(_: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let target = args
        .get_or_undefined(0)
        .as_object()
        .expect("the prelude passes `new.target`");
    let kind = args.get_or_undefined(1).to_u32(context)? as usize;
    let realm = target.get_function_realm(context)?;
    let asking = context.enter_realm(realm);
    let constructor = Prelude::of(context).errors[kind].clone();
    context.enter_realm(asking);
    constructor.get(JsString::from("prototype"), context)
}

/// What the [`PRELUDE`] made in a realm. Every realm that has the namespace has one; it needs no
/// store.
#[derive(Trace, Finalize)]
pub(super) struct Prelude {
    errors: Vec<JsObject>,
    to_list: JsObject,
    freeze: JsObject,
}

#[derive(Trace, Finalize, JsData)]
struct RealmPrelude(Gc<Prelude>);

impl Prelude {
    /// The prelude's functions of the current realm, made at the first use.
    pub(super) fn of(context: &mut Context) -> Gc<Prelude> {
        if let Some(prelude) = context.realm().host_defined().get::<RealmPrelude>() {
            return prelude.0.clone();
        }
        let prelude = Prelude::new(context);
        context
            .realm()
            .host_defined_mut()
            .insert(RealmPrelude(prelude.clone()));
        prelude
    }

    fn new(context: &mut Context) -> Gc<Prelude> {
        let fallback = NativeFunction::from_fn_ptr(error_prototype).to_js_function(context.realm());
        let made = {
            let unstopped = Unstopped::new(context);
            let prelude = unstopped
                .context
                .eval(Source::from_bytes(PRELUDE))
                .expect("the prelude of WebAssembly runs in a new realm");
            prelude
                .as_callable()
                .expect("the prelude is a function")
                .call(&JsValue::undefined(), &[fallback.into()], unstopped.context)
                .expect("the prelude of WebAssembly runs in a new realm")
        };
        let made = made.as_object().expect("the prelude gives an array");
        let mut item = |index: u32| {
            made.get(index, context)
                .ok()
                .and_then(|value| value.as_object())
                .expect("the prelude's array holds functions")
        };
        Gc::new(Prelude {
            errors: vec![item(0), item(1), item(2)],
            to_list: item(3),
            freeze: item(4),
        })
    }

    pub(super) fn error_constructors(&self) -> impl Iterator<Item = (&'static str, JsObject)> {
        ERRORS.into_iter().zip(self.errors.iter().cloned())
    }

    /// A new error of one of the three types.
    pub(super) fn error(&self, kind: ErrorKind, message: &str, context: &mut Context) -> JsError {
        let message = JsValue::from(JsString::from(message));
        match self.errors[kind as usize].construct(&[message], None, context) {
            Ok(error) => JsError::from_opaque(error.into()),
            Err(error) => error,
        }
    }
}

/// What a realm has in a store: made at the first memory, table, global, tag or instance, not
/// with the realm, so that a realm that uses none has no store. It is in the realm's host data
/// and owns the store: nothing drops the store while something holds the state.
#[derive(Trace, Finalize)]
pub(super) struct State {
    /// The store of the realm's instances. It holds no JavaScript value.
    #[unsafe_ignore_trace]
    store: RefCell<Store<Limits>>,
    /// The JavaScript functions that host functions call, by their number.
    imports: GcRefCell<Vec<JsObject>>,
    /// The function objects of the exported functions, each with its function.
    exports: GcRefCell<Vec<Export>>,
    /// The place in `exports` of each function, by what [`identity`] gives.
    #[unsafe_ignore_trace]
    by_function: RefCell<HashMap<(usize, usize), usize>>,
    /// The place in `exports` of each function object, by its address. `exports` keeps the
    /// object, and Boa's collector moves nothing.
    #[unsafe_ignore_trace]
    by_object: RefCell<HashMap<usize, usize>>,
    /// The memories, tables and globals that script has handles of.
    #[unsafe_ignore_trace]
    items: RefCell<Vec<Item>>,
    /// The objects that stand for them: the handles, and what `script` made for them.
    wrappers: GcRefCell<Vec<JsObject>>,
    /// The place in `items` of each of those objects, by its address.
    #[unsafe_ignore_trace]
    by_wrapper: RefCell<HashMap<usize, usize>>,
    /// The buffers of memories that are not detached.
    buffers: GcRefCell<Vec<Buffer>>,
    /// The values that Wasm holds references to.
    externals: Externals,
    /// From the object of each exception that script has to its handle.
    exceptions: JsWeakMap,
    /// The place of `JSTag` in `items`, once it is made.
    #[unsafe_ignore_trace]
    js_tag: Cell<Option<usize>>,
    js_tag_object: GcRefCell<Option<JsObject>>,
    prelude: Gc<Prelude>,
}

#[derive(Trace, Finalize)]
struct Export {
    object: JsObject,
    #[unsafe_ignore_trace]
    function: Func,
}

#[derive(Trace, Finalize, JsData)]
struct RealmState(Gc<State>);

/// The states of a context's realms, held weakly: they tell an object of another realm from a
/// value of script.
#[derive(Default, Trace, Finalize, JsData)]
struct States(GcRefCell<Vec<WeakGc<State>>>);

/// A context whose script nothing stops: no interrupt and no limit on depth. For the prelude,
/// which must run whenever a realm's state is made. The host's flag and limits are put back by
/// the drop; a request made meanwhile is in the flag, which is not touched.
struct Unstopped<'a> {
    context: &'a mut Context,
    interrupt: Arc<AtomicBool>,
    limits: RuntimeLimits,
}

impl<'a> Unstopped<'a> {
    fn new(context: &'a mut Context) -> Self {
        let interrupt = context.interrupt_flag();
        let limits = context.runtime_limits();
        context.set_interrupt_flag(Arc::default());
        let mut unlimited = limits;
        unlimited.set_recursion_limit(usize::MAX);
        unlimited.set_stack_size_limit(usize::MAX);
        unlimited.disable_loop_iteration_limit();
        context.set_runtime_limits(unlimited);
        Unstopped {
            context,
            interrupt,
            limits,
        }
    }
}

impl Drop for Unstopped<'_> {
    fn drop(&mut self) {
        self.context.set_interrupt_flag(self.interrupt.clone());
        self.context.set_runtime_limits(self.limits);
    }
}

/// One entry into Wasm. What a level of the calls between script and Wasm has of its own is here
/// and not in the realm's state, where a second level would overwrite it.
struct Frame {
    context: *mut Context,
    /// The realm whose store runs. It is kept alive for the length of the call, so script may
    /// remove the frame of a document that owns it.
    state: Gc<State>,
    /// The `Caller` of the host function that is running script for this entry, or null.
    caller: *mut c_void,
    /// What an imported function threw that no Wasm may catch, on its way through Wasm.
    thrown: Option<JsError>,
    /// What imported functions threw that Wasm may catch.
    carried: Vec<exceptions::Carried>,
}

thread_local! {
    static FRAMES: RefCell<Vec<Frame>> = const { RefCell::new(Vec::new()) };
}

/// The entry that this value pushed, popped when it is dropped.
struct Entry;

impl Entry {
    fn new(context: &mut Context, state: Gc<State>) -> JsResult<Entry> {
        if stack_is_short() {
            return Err(too_deep());
        }
        FRAMES.with_borrow_mut(|frames| {
            if frames.len() >= DEPTH_LIMIT {
                return Err(too_deep());
            }
            frames.push(Frame {
                context: ptr::from_mut(context),
                state,
                caller: ptr::null_mut(),
                thrown: None,
                carried: Vec::new(),
            });
            Ok(Entry)
        })
    }

    /// Takes the exception that a host function of this entry left.
    fn thrown(&self) -> Option<JsError> {
        FRAMES.with_borrow_mut(|frames| frames.last_mut().and_then(|frame| frame.thrown.take()))
    }
}

impl Drop for Entry {
    fn drop(&mut self) {
        // Taken out of the list before it is dropped, which may free a store.
        let frame = FRAMES.with_borrow_mut(Vec::pop);
        drop(frame);
    }
}

/// The `Caller` that an access took out of an entry, which goes back when this is dropped.
struct PutBack {
    index: usize,
    caller: *mut c_void,
}

impl Drop for PutBack {
    fn drop(&mut self) {
        FRAMES.with_borrow_mut(|frames| frames[self.index].caller = self.caller);
    }
}

/// The `Caller` of a host function, in the top entry while the host function runs.
struct Lent;

impl Lent {
    fn new(caller: &mut Caller<'_, Limits>) -> Lent {
        let caller = ptr::from_mut(caller).cast();
        FRAMES.with_borrow_mut(|frames| {
            frames
                .last_mut()
                .expect("Wasm runs only inside an entry")
                .caller = caller;
        });
        Lent
    }
}

impl Drop for Lent {
    fn drop(&mut self) {
        FRAMES.with_borrow_mut(|frames| {
            if let Some(frame) = frames.last_mut() {
                frame.caller = ptr::null_mut();
            }
        });
    }
}

fn stack_is_short() -> bool {
    stacker::remaining_stack().is_some_and(|left| left < STACK_LEFT)
}

fn too_deep() -> JsError {
    met("depth of calls");
    JsNativeError::range()
        .with_message("Maximum call stack size exceeded")
        .into()
}

impl State {
    /// The state of the current realm, made at the first use.
    pub(super) fn of(context: &mut Context) -> Gc<State> {
        if let Some(state) = context.realm().host_defined().get::<RealmState>() {
            return state.0.clone();
        }
        let state = State::new(context);
        context
            .realm()
            .host_defined_mut()
            .insert(RealmState(state.clone()));
        if context.get_data::<States>().is_none() {
            context.insert_data(States::default());
        }
        let weak = WeakGc::new(&state);
        let states = context.get_data::<States>().expect("inserted above");
        let mut states = states.0.borrow_mut();
        states.retain(|state| state.upgrade().is_some());
        states.push(weak);
        state
    }

    /// Whether `value` is a global of some realm of the context.
    fn is_a_global(value: &JsValue, context: &Context) -> bool {
        context.get_data::<States>().is_some_and(|states| {
            states
                .0
                .borrow()
                .iter()
                .filter_map(WeakGc::upgrade)
                .any(|state| matches!(objects::item_for(&state, value), Some((Item::Global(_), _))))
        })
    }

    fn new(context: &mut Context) -> Gc<State> {
        let prelude = Prelude::of(context);
        let exceptions = JsWeakMap::new(context);

        let interrupt = context.interrupt_flag();
        let mut store = Store::new(engine(), Limits::default());
        store.limiter(|limits| limits);
        // Wasmtime asks this when the engine's epoch has moved, which `interrupt` does for
        // every thread: each looks at its own flag.
        store.epoch_deadline_callback(move |_| {
            Ok(if interrupt.load(Ordering::Acquire) {
                UpdateDeadline::Interrupt
            } else {
                UpdateDeadline::Continue(1)
            })
        });
        Gc::new(State {
            store: RefCell::new(store),
            imports: GcRefCell::new(Vec::new()),
            exports: GcRefCell::new(Vec::new()),
            by_function: RefCell::default(),
            by_object: RefCell::default(),
            items: RefCell::default(),
            wrappers: GcRefCell::new(Vec::new()),
            by_wrapper: RefCell::default(),
            buffers: GcRefCell::new(Vec::new()),
            externals: Externals::default(),
            exceptions,
            js_tag: Cell::default(),
            js_tag_object: GcRefCell::new(None),
            prelude,
        })
    }

    /// A new error of one of the three types.
    pub(super) fn error(&self, kind: ErrorKind, message: &str, context: &mut Context) -> JsError {
        self.prelude.error(kind, message, context)
    }

    /// Runs `body` with the store: through the `Caller` of the top-most entry of this realm that
    /// has one, and borrowed otherwise. `body` must not run script, other than by a call into
    /// Wasm that pushes an entry of its own.
    ///
    /// A `RangeError` if the store is in use and no `Caller` leads to it.
    fn with_store<R>(
        this: &Gc<State>,
        body: impl FnOnce(StoreContextMut<'_, Limits>) -> R,
    ) -> JsResult<R> {
        // Taken out of its entry while it is in use, so that no second reference is made of it,
        // and put back by the drop, also when `body` panics.
        let taken = FRAMES.with_borrow_mut(|frames| {
            let index = frames
                .iter()
                .rposition(|frame| Gc::ptr_eq(&frame.state, this) && !frame.caller.is_null())?;
            let caller = std::mem::replace(&mut frames[index].caller, ptr::null_mut());
            Some(PutBack { index, caller })
        });
        match taken {
            None => match this.store.try_borrow_mut() {
                Ok(mut store) => Ok(body(store.as_context_mut())),
                Err(_) => Err(JsNativeError::range()
                    .with_message("WebAssembly is in use and cannot be entered here")
                    .into()),
            },
            // SAFETY: a host function put the pointer to its `Caller` into its entry and is
            // waiting for the script that made this access, so it does not use the `Caller`
            // meanwhile.
            Some(taken) => {
                let caller = unsafe { &mut *taken.caller.cast::<Caller<'_, Limits>>() };
                Ok(body(caller.as_context_mut()))
            },
        }
    }

    /// Runs Wasm: an entry is pushed for the host functions that it calls, and what stops it
    /// becomes the exception that script sees.
    fn run<R>(
        this: &Gc<State>,
        context: &mut Context,
        body: impl FnOnce(StoreContextMut<'_, Limits>) -> wasmtime::Result<R>,
    ) -> JsResult<R> {
        let interrupt = context.interrupt_flag();
        let (result, thrown, left) = State::with_store(this, |mut store| {
            let entry = Entry::new(context, this.clone())?;
            store.set_epoch_deadline(1);
            // Looked at after the deadline is set, so that no request is missed between them.
            let result = if interrupt.load(Ordering::Acquire) {
                Err(Trap::Interrupt.into())
            } else {
                body(store.as_context_mut())
            };
            let left = match &result {
                Err(error) if error.is::<ThrownException>() => exceptions::take(this, store),
                _ => None,
            };
            JsResult::Ok((result, entry.thrown(), left))
        })??;
        if !this.buffers.borrow().is_empty() {
            State::with_store(this, |store| {
                objects::refresh_grown(this, store.as_context());
            })?;
        }
        match result {
            Ok(value) => Ok(value),
            Err(error) => Err(match (thrown, error.downcast_ref::<Trap>()) {
                // The imported function's own error, the interrupt included, as it was thrown.
                (Some(thrown), _) => thrown,
                (None, _) if left.is_some() => {
                    left.expect("looked at above").into_error(this, context)
                },
                (None, Some(Trap::Interrupt)) => RuntimeLimitError::Interrupted.into(),
                (None, Some(Trap::StackOverflow)) => too_deep(),
                (None, Some(trap)) => this.error(ErrorKind::Runtime, &trap.to_string(), context),
                (None, None) => values::no_room(&error).unwrap_or_else(|| {
                    this.error(ErrorKind::Runtime, &format!("{error:#}"), context)
                }),
            }),
        }
    }
}

/// The value of Wasm for a JavaScript value. Runs script (`valueOf`).
fn to_wasm(value: &JsValue, ty: &ValType, context: &mut Context) -> JsResult<Val> {
    Ok(match ty {
        ValType::I32 => Val::I32(value.to_i32(context)?),
        ValType::I64 => Val::I64(value.to_big_int64(context)?),
        ValType::F32 => Val::F32((value.to_number(context)? as f32).to_bits()),
        ValType::F64 => Val::F64(value.to_number(context)?.to_bits()),
        ValType::V128 | ValType::Ref(_) => return Err(cannot_cross(ty)),
    })
}

fn to_js(value: &Val) -> JsResult<JsValue> {
    Ok(match *value {
        Val::I32(value) => JsValue::from(value),
        Val::I64(value) => JsValue::from(JsBigInt::from(value)),
        Val::F32(bits) => JsValue::from(f64::from(f32::from_bits(bits))),
        Val::F64(bits) => JsValue::from(f64::from_bits(bits)),
        _ => {
            return Err(JsNativeError::typ()
                .with_message("a value of this type cannot cross into JavaScript")
                .into());
        },
    })
}

fn cannot_cross(ty: &ValType) -> JsError {
    JsNativeError::typ()
        .with_message(format!(
            "a value of type {ty} cannot cross into WebAssembly"
        ))
        .into()
}

fn can_cross(ty: &FuncType) -> JsResult<()> {
    match ty.params().chain(ty.results()).find(|ty| match ty {
        ValType::V128 => true,
        ValType::Ref(reference) => !matches!(
            reference.heap_type(),
            HeapType::Extern |
                HeapType::NoExtern |
                HeapType::Func |
                HeapType::NoFunc |
                HeapType::ConcreteFunc(_)
        ),
        _ => false,
    }) {
        Some(ty) => Err(cannot_cross(&ty)),
        None => Ok(()),
    }
}

fn same_signature(one: &FuncType, other: &FuncType) -> bool {
    let same = |a: Vec<ValType>, b: Vec<ValType>| {
        a.len() == b.len() && a.iter().zip(&b).all(|(a, b)| ValType::eq(a, b))
    };
    same(one.params().collect(), other.params().collect()) &&
        same(one.results().collect(), other.results().collect())
}

/// The body of every host function: calls the imported JavaScript function `number`.
fn host_function(
    number: usize,
    types: &[ValType],
    mut caller: Caller<'_, Limits>,
    params: &[Val],
    results: &mut [Val],
) -> wasmtime::Result<()> {
    let (context, state) = FRAMES.with_borrow(|frames| {
        let frame = frames.last().expect("Wasm runs only inside an entry");
        (frame.context, frame.state.clone())
    });
    let function = state.imports.borrow()[number].clone();
    objects::refresh_grown(&state, caller.as_context());
    let arguments = params
        .iter()
        .map(|value| Crossing::of(&state, caller.as_context(), value))
        .collect::<wasmtime::Result<Vec<_>>>()
        .map_err(|error| type_error(&format!("{error:#}")));

    let outcome = arguments.and_then(|arguments| {
        let lent = Lent::new(&mut caller);
        // `caller` is not used again until the pointer is taken back below.
        // Script may recurse as deep as Boa lets it, on what is left of the stack here.
        let outcome = if stack_is_short() {
            Err(too_deep())
        } else {
            call_script(
                &function,
                &state,
                arguments,
                types,
                // SAFETY: the pointer was made from the `&mut Context` of the entry, which
                // waits for this function to return and is not used meanwhile.
                unsafe { &mut *context },
            )
        };
        drop(lent);
        outcome
    });
    let outcome = outcome.and_then(|values| {
        for (result, value) in results.iter_mut().zip(values) {
            *result = value.root(&state, &mut caller).map_err(|error| {
                values::no_room(&error).unwrap_or_else(|| type_error(&format!("{error:#}")))
            })?;
        }
        Ok(())
    });

    // Every error of this function goes this way: a start function that ends with another one
    // would look to `instantiate` as if Wasmtime had refused the instance, which the store
    // keeps.
    outcome.map_err(|error| {
        // What script can catch, Wasm can too. The interrupt and Boa's limits are neither.
        if error.as_engine().is_none() &&
            // SAFETY: the script that used the context has returned.
            let Some(thrown) = exceptions::throw(&state, &mut caller, &error, unsafe {
                &mut *context
            })
        {
            return thrown;
        }
        // Kept as the `JsError`, not as a value: the interrupt is none and stays uncatchable.
        FRAMES.with_borrow_mut(|frames| {
            if let Some(frame) = frames.last_mut() {
                frame.thrown = Some(error);
            }
        });
        wasmtime::Error::new(Thrown)
    })
}

/// What unwinds Wasm when an imported function threw.
#[derive(Debug)]
struct Thrown;

impl std::fmt::Display for Thrown {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("the imported function threw")
    }
}

impl std::error::Error for Thrown {}

fn call_script(
    function: &JsObject,
    state: &Gc<State>,
    params: Vec<Crossing>,
    results: &[ValType],
    context: &mut Context,
) -> JsResult<Vec<Crossing>> {
    let arguments = params
        .into_iter()
        .map(|value| value.into_js(state, context))
        .collect::<JsResult<Vec<_>>>()?;
    let returned = function.call(&JsValue::undefined(), &arguments, context)?;
    match results {
        [] => Ok(Vec::new()),
        [ty] => Ok(vec![to_crossing(state, &returned, ty, context)?]),
        _ => {
            let list = state
                .prelude
                .to_list
                .call(&JsValue::undefined(), &[returned], context)?;
            let list = list.as_object().expect("a spread gives an array");
            let length = list.get(key("length"), context)?.to_length(context)?;
            if length != results.len() as u64 {
                return Err(JsNativeError::typ()
                    .with_message("the imported function returned a wrong number of values")
                    .into());
            }
            results
                .iter()
                .enumerate()
                .map(|(index, ty)| {
                    let value = list.get(index, context)?;
                    to_crossing(state, &value, ty, context)
                })
                .collect()
        },
    }
}

/// What the exported function object `index` of a state does when script calls it.
fn call_export(
    _: &JsValue,
    args: &[JsValue],
    (state, index): &(Gc<State>, usize),
    context: &mut Context,
) -> JsResult<JsValue> {
    let function = state.exports.borrow()[*index].function;
    let ty = State::with_store(state, |store| function.ty(&store))?;
    can_cross(&ty)?;
    let undefined = JsValue::undefined();
    let params = ty
        .params()
        .enumerate()
        .map(|(i, ty)| to_crossing(state, args.get(i).unwrap_or(&undefined), &ty, context))
        .collect::<JsResult<Vec<_>>>()?;
    let count = ty.results().len();
    let results = State::run(state, context, |store| {
        let mut scope = RootScope::new(store);
        let params = params
            .iter()
            .map(|value| value.root(state, &mut scope))
            .collect::<wasmtime::Result<Vec<_>>>()?;
        let mut results = vec![Val::I32(0); count];
        function.call(&mut scope, &params, &mut results)?;
        results
            .iter()
            .map(|value| Crossing::of(state, &scope, value))
            .collect::<wasmtime::Result<Vec<_>>>()
    })?;
    let mut results = results
        .into_iter()
        .map(|value| value.into_js(state, context))
        .collect::<JsResult<Vec<_>>>()?;
    match results.len() {
        0 => Ok(JsValue::undefined()),
        1 => Ok(results.remove(0)),
        _ => Ok(boa_engine::object::builtins::JsArray::from_iter(results, context).into()),
    }
}

/// What is the same for every address that Wasmtime has of one function: an imported function has
/// a copy of its `VMFuncRef` in each instance that imports it, and a table may give out any.
fn identity(function: Func, store: impl AsContextMut) -> (usize, usize) {
    let funcref = function.to_raw(store).cast::<usize>();
    // SAFETY: `to_raw` gives a `VMFuncRef` of the store, which lives. It is `repr(C)`: the call
    // from the host, the call from Wasm, the type's index and the context, a word each. The
    // index does not fill its word and the rest is padding, so only words 0 and 3 are read.
    // This is Wasmtime's own layout, pinned to one version; the test
    // `a_function_read_from_a_table_is_the_exported_one` fails if it changes.
    unsafe { (funcref.read(), funcref.add(3).read()) }
}

/// The function object of an exported function: one for each function of the store.
fn export_object(
    state: &Gc<State>,
    function: Func,
    name: u32,
    context: &mut Context,
) -> JsResult<JsObject> {
    let (identity, length) = State::with_store(state, |mut store| {
        (
            identity(function, &mut store),
            function.ty(&store).params().len(),
        )
    })?;
    if let Some(&index) = state.by_function.borrow().get(&identity) {
        return Ok(state.exports.borrow()[index].object.clone());
    }
    let index = state.exports.borrow().len();
    let object: JsObject = FunctionObjectBuilder::new(
        context.realm(),
        NativeFunction::from_copy_closure_with_captures(call_export, (state.clone(), index)),
    )
    .name(JsString::from(name.to_string()))
    .length(length)
    .build()
    .into();
    state.by_function.borrow_mut().insert(identity, index);
    state
        .by_object
        .borrow_mut()
        .insert(object_to_raw(&object) as usize, index);
    state.exports.borrow_mut().push(Export {
        object: object.clone(),
        function,
    });
    Ok(object)
}

/// What an import is linked to, found by reading the import object.
enum Found {
    /// An exported function of this store, and its function object.
    Wasm(Func, JsObject),
    /// A JavaScript function.
    Script(JsObject, FuncType),
    /// A memory, table, global or tag of this store, and its object.
    Item(Item, JsObject),
    /// The value of an immutable global, for which a global is made.
    Value(GlobalType, Crossing),
}

/// Reads the imports of `module`, in its order.
fn read_imports(
    state: &Gc<State>,
    module: &Module,
    imports: Option<JsObject>,
    context: &mut Context,
) -> JsResult<Vec<Found>> {
    let needed: Vec<_> = module.inner.imports().collect();
    if needed.is_empty() {
        return Ok(Vec::new());
    }
    let Some(imports) = imports else {
        return Err(JsNativeError::typ()
            .with_message("the module has imports, and there is no import object")
            .into());
    };
    let mut found = Vec::with_capacity(needed.len());
    for import in needed {
        let (space, name) = (import.module(), import.name());
        let object = imports.get(key(space), context)?;
        let Some(object) = object.as_object() else {
            return Err(JsNativeError::typ()
                .with_message(format!("the import module \"{space}\" is not an object"))
                .into());
        };
        let value = object.get(key(name), context)?;
        let link = |what: &str, context: &mut Context| {
            state.error(
                ErrorKind::Link,
                &format!("\"{space}\".\"{name}\" {what}"),
                context,
            )
        };
        let wanted = import.ty();
        if let ExternType::Func(ty) = &wanted {
            let ty = ty.clone();
            let Some(function) = value.as_callable() else {
                return Err(link("is not a function", context));
            };
            let exported = state
                .by_object
                .borrow()
                .get(&(object_to_raw(&function) as usize))
                .map(|&index| state.exports.borrow()[index].function);
            found.push(match exported {
                Some(exported) => {
                    let has = State::with_store(state, |store| exported.ty(&store))?;
                    if !same_signature(&has, &ty) {
                        return Err(link("has another signature", context));
                    }
                    Found::Wasm(exported, function)
                },
                None => Found::Script(function, ty),
            });
            continue;
        }
        if let Some((item, object)) = objects::item_for(state, &value) {
            let fits = State::with_store(state, |store| {
                objects::matches(store.as_context(), item, &wanted)
            })?;
            if !fits {
                return Err(link("is of another kind or type", context));
            }
            found.push(Found::Item(item, object));
            continue;
        }
        let ExternType::Global(ty) = wanted else {
            return Err(link(
                "is not a memory, table, global or tag of this realm, as it must be",
                context,
            ));
        };
        // One of this realm was found above. One of another is not a value: it is refused.
        if State::is_a_global(&value, context) {
            return Err(link("is a global of another realm", context));
        }
        let content = ty.content();
        let number = match content {
            ValType::I64 => value.is_bigint(),
            ValType::I32 | ValType::F32 | ValType::F64 => value.is_number(),
            ValType::V128 => false,
            ValType::Ref(_) => true,
        };
        if ty.mutability() != Mutability::Const || !number {
            return Err(link("must be a WebAssembly.Global", context));
        }
        let value = match to_crossing(state, &value, content, context) {
            Ok(value) => value,
            Err(_) => return Err(link("is not a value of the global's type", context)),
        };
        found.push(Found::Value(ty, value));
    }
    Ok(found)
}

/// Instantiates `module` in the store of the current realm and makes its exports object.
pub(super) fn instantiate(
    module: &Module,
    imports: Option<JsObject>,
    context: &mut Context,
) -> JsResult<JsObject> {
    let state = State::of(context);
    let found = read_imports(&state, module, imports, context)?;
    // What an export of an import is: the object that the import was linked to, by the kind and
    // the place among the imports of that kind, which is the index in the module.
    let mut objects_by_index: HashMap<(Kind, u32), JsObject> = HashMap::new();
    let mut counts: HashMap<Kind, u32> = HashMap::new();
    for (found, import) in found.iter().zip(module.inner.imports()) {
        let kind = Kind::of(&import.ty());
        let count = counts.entry(kind).or_default();
        if let Found::Wasm(_, object) | Found::Item(_, object) = found {
            objects_by_index.insert((kind, *count), object.clone());
        }
        *count += 1;
    }
    let externs = found
        .into_iter()
        .map(|found| match found {
            Found::Wasm(function, _) => Ok(function.into()),
            Found::Item(item, _) => Ok(item.into()),
            Found::Value(ty, value) => objects::new_global(&state, ty, &value).map(Extern::from),
            Found::Script(function, ty) => {
                let number = state.imports.borrow().len();
                state.imports.borrow_mut().push(function);
                let types: Vec<ValType> = ty.results().collect();
                State::with_store(&state, |store| {
                    Func::new(store, ty, move |caller, params, results| {
                        host_function(number, &types, caller, params, results)
                    })
                    .into()
                })
            },
        })
        .collect::<JsResult<Vec<Extern>>>()?;

    // The start function runs here. What stops it, or a segment that does not fit, is a trap.
    // What Wasmtime refuses before that is a limit, or an allocation that failed.
    let mut refused = None;
    let instance = State::run(&state, context, |mut store| {
        let required = module.inner.resources_required();
        let before = store.data().taken();
        if !store
            .data_mut()
            .take_instance(required.num_memories as usize, required.num_tables as usize)
        {
            refused = Some("too many instances, tables or memories".to_owned());
            return Ok(None);
        }
        // An instantiation that traps leaves its instance in the store.
        store.data_mut().keep(&module.code);
        match Instance::new(&mut store, &module.inner, &externs) {
            // These end a start function that ran, and the store keeps its instance. The last
            // is a `throw` of Wasm's own that the heap of references had no room for.
            Err(error)
                if !error.is::<Trap>() &&
                    !error.is::<Thrown>() &&
                    !error.is::<ThrownException>() &&
                    !error.is::<GcHeapOutOfMemory<()>>() =>
            {
                store.data_mut().give_back(before);
                refused = Some(format!("{error:#}"));
                Ok(None)
            },
            instance => instance.map(Some),
        }
    })?;
    let Some(instance) = instance else {
        return Err(JsNativeError::range()
            .with_message(refused.unwrap_or_default())
            .into());
    };

    let exports = JsObject::with_null_proto();
    for export in module.inner.exports() {
        let external = State::with_store(&state, |mut store| {
            instance.get_export(&mut store, export.name())
        })?;
        let kind = Kind::of(&export.ty());
        // The index in the module, which is also the name of a function.
        let index = module.sections.export_indexes.get(export.name()).copied();
        let known = index.and_then(|index| objects_by_index.get(&(kind, index)).cloned());
        let object = match known {
            Some(object) => object,
            None => {
                let object = match external {
                    Some(Extern::Func(function)) => {
                        export_object(&state, function, index.unwrap_or(0), context)?
                    },
                    Some(external) => {
                        let item = match external {
                            Extern::Memory(memory) => Item::Memory(memory),
                            Extern::Table(table) => Item::Table(table),
                            Extern::Global(global) => Item::Global(global),
                            Extern::Tag(tag) => Item::Tag(tag),
                            // There are no shared memories.
                            _ => continue,
                        };
                        objects::wrap(&objects::add(&state, item), context)?
                    },
                    None => continue,
                };
                if let Some(index) = index {
                    objects_by_index.insert((kind, index), object.clone());
                }
                object
            },
        };
        exports.create_data_property_or_throw(key(export.name()), object, context)?;
    }
    state
        .prelude
        .freeze
        .call(&JsValue::undefined(), &[exports.clone().into()], context)?;
    Ok(exports)
}
