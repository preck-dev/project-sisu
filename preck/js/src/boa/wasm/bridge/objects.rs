// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Memories, tables, globals and the handles of tags (`docs/design/boa-swap/milestone-8.md`, sections 3 and 6).
//!
//! Script reaches each through a **handle**, an object of the engine that names the state of a
//! realm and a place in its list. `script` keeps the handle in its DOM object and tells the
//! state, with [`bind`], which object that is, so that an import finds it again. A handle is its
//! own object until then, which is all a test on a plain context needs.
//!
//! # The `unsafe` of a buffer
//!
//! `memory.buffer` is an `ArrayBuffer` over the very bytes that Wasm uses. That is sound because
//! a memory never moves (`memory_may_move(false)`), so the pointer stays good while the store
//! lives; because the buffer's detach key is the handle, which keeps the state and so the store
//! alive as long as the buffer; and because there is one buffer of a memory at a time, which is
//! detached before another is made. Wasm runs only when script calls it, and a built-in of Boa
//! holds no borrow of a buffer while it runs script.
//!
//! A buffer of `toResizableBuffer` stays when the memory grows and gets the new length instead.
//! A memory never gets smaller, so a length that was not yet brought up to date is inside it.

use std::ptr::NonNull;
use std::sync::OnceLock;

use boa_engine::object::builtins::JsArrayBuffer;
use boa_engine::{Context, JsData, JsError, JsNativeError, JsObject, JsResult, JsValue};
use boa_gc::{Finalize, Gc, Trace};
use wasmtime::{
    Extern, ExternType, Func, Global, GlobalType, Memory, MemoryType, Mutability, Ref, RefType,
    RootScope, StoreContext, Table, TableType, Tag, Val, ValType,
};

use super::values::{Crossing, no_room, to_crossing};
use super::{State, export_object};
use crate::boa::context::{JSContext, in_native_function};
use crate::boa::dom::ContextAccess;
use crate::boa::jsapi::JSObject;
use crate::boa::jsval::JSVal;
use crate::boa::object::{object_from_raw, object_to_raw};
use crate::boa::value::{from_jsval, to_jsval};
use crate::boa::wasm::Kind;

/// A page of a memory.
const PAGE: u64 = 65_536;
/// The most pages of a memory with addresses of 32 bits.
const MOST_PAGES: u32 = 65_536;

/// Makes the object of the interface of `kind` for a handle, and gives it. It is called for the
/// memories, tables and globals that an instance exports.
pub type Wrap = fn(&mut JSContext, Kind, *mut JSObject) -> *mut JSObject;

static WRAP: OnceLock<Wrap> = OnceLock::new();

/// Makes the `Exception` object of a handle, binds it with
/// [`exception_bind`](super::exception_bind), and gives it.
pub type WrapException = fn(&mut JSContext, *mut JSObject) -> *mut JSObject;

pub(super) static EXCEPTION_WRAP: OnceLock<WrapException> = OnceLock::new();

/// Sets how `script` makes its objects. Without it, an export or an exception is the handle
/// itself.
pub fn set_wrapper(wrap: Wrap, exception: WrapException) {
    let _ = WRAP.set(wrap);
    let _ = EXCEPTION_WRAP.set(exception);
}

/// The type of a global or of a table's elements, as the JavaScript interface names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValueKind {
    /// `i32`.
    I32,
    /// `i64`.
    I64,
    /// `f32`.
    F32,
    /// `f64`.
    F64,
    /// `v128`, which cannot cross into script.
    V128,
    /// `externref`, a reference to any value of script.
    ExternRef,
    /// `anyfunc`, a reference to a function.
    FuncRef,
}

/// What a handle stands for.
#[derive(Clone, Copy)]
pub(super) enum Item {
    Memory(Memory),
    Table(Table),
    Global(Global),
    Tag(Tag),
}

impl Item {
    fn kind(self) -> Kind {
        match self {
            Item::Memory(_) => Kind::Memory,
            Item::Table(_) => Kind::Table,
            Item::Global(_) => Kind::Global,
            Item::Tag(_) => Kind::Tag,
        }
    }
}

/// The data of a handle.
#[derive(Trace, Finalize, JsData)]
struct Handle {
    state: Gc<State>,
    index: usize,
}

/// The buffer of a memory that script holds.
#[derive(Trace, Finalize)]
pub(super) struct Buffer {
    index: usize,
    #[unsafe_ignore_trace]
    memory: Memory,
    object: JsObject,
    /// The handle, which is the buffer's detach key.
    key: JsValue,
    /// The bytes that the buffer has.
    length: usize,
    /// Whether it is a buffer of `toResizableBuffer`, which follows the memory.
    resizable: bool,
}

pub(super) fn type_error(message: &str) -> JsError {
    JsNativeError::typ().with_message(message.to_owned()).into()
}

pub(super) fn range_error(message: &str) -> JsError {
    JsNativeError::range()
        .with_message(message.to_owned())
        .into()
}

/// Leaves the error of `result` pending.
pub(super) fn pend<T>(cx: &mut JSContext, result: JsResult<T>) -> Result<T, ()> {
    result.map_err(|error| cx.set_pending(error))
}

/// The object that `pointer`, which the caller holds rooted, points at.
pub(super) fn object_at(pointer: *mut JSObject) -> JsResult<JsObject> {
    let pointer = NonNull::new(pointer).ok_or_else(|| type_error("not an object"))?;
    // SAFETY: the caller of the public function holds the object rooted.
    Ok(unsafe { object_from_raw(pointer) })
}

pub(super) fn resolve(handle: *mut JSObject) -> JsResult<(Gc<State>, usize, JsObject)> {
    let object = object_at(handle)?;
    let (state, index) = {
        let handle = object
            .downcast_ref::<Handle>()
            .ok_or_else(|| type_error("not an object of WebAssembly"))?;
        (handle.state.clone(), handle.index)
    };
    Ok((state, index, object))
}

fn item_of(state: &State, index: usize) -> Item {
    state.items.borrow()[index]
}

fn memory_of(handle: *mut JSObject) -> JsResult<(Gc<State>, usize, Memory, JsObject)> {
    let (state, index, object) = resolve(handle)?;
    match item_of(&state, index) {
        Item::Memory(memory) => Ok((state, index, memory, object)),
        _ => Err(type_error("not a Memory")),
    }
}

fn table_of(handle: *mut JSObject) -> JsResult<(Gc<State>, Table)> {
    let (state, index, _) = resolve(handle)?;
    match item_of(&state, index) {
        Item::Table(table) => Ok((state, table)),
        _ => Err(type_error("not a Table")),
    }
}

fn global_of(handle: *mut JSObject) -> JsResult<(Gc<State>, Global)> {
    let (state, index, _) = resolve(handle)?;
    match item_of(&state, index) {
        Item::Global(global) => Ok((state, global)),
        _ => Err(type_error("not a Global")),
    }
}

/// A new handle for `item` of `state`, which is its own object until it is [`bind`]ed.
pub(super) fn add(state: &Gc<State>, item: Item) -> JsObject {
    let index = state.items.borrow().len();
    state.items.borrow_mut().push(item);
    handle_of(state, index)
}

/// A new handle for the item at `index`.
pub(super) fn handle_of(state: &Gc<State>, index: usize) -> JsObject {
    let handle = JsObject::from_proto_and_data(
        None,
        Handle {
            state: state.clone(),
            index,
        },
    );
    remember(state, handle.clone(), index);
    handle
}

fn remember(state: &State, object: JsObject, index: usize) {
    state
        .by_wrapper
        .borrow_mut()
        .insert(object_to_raw(&object) as usize, index);
    state.wrappers.borrow_mut().push(object);
}

/// The object that script has for `handle`, made by the [`Wrap`] of `script`.
pub(super) fn wrap(handle: &JsObject, context: &mut Context) -> JsResult<JsObject> {
    let Some(make) = WRAP.get() else {
        return Ok(handle.clone());
    };
    let pointer = object_to_raw(handle);
    let (state, index, _) = resolve(pointer)?;
    let kind = item_of(&state, index).kind();
    let made = in_native_function(context, |cx| make(cx, kind, pointer))?;
    let wrapper = object_at(made)?;
    remember(&state, wrapper.clone(), index);
    Ok(wrapper)
}

/// Says that `wrapper` is the object that script has for `handle`.
pub fn bind(handle: *mut JSObject, wrapper: *mut JSObject) {
    if let (Ok((state, index, _)), Ok(wrapper)) = (resolve(handle), object_at(wrapper)) {
        remember(&state, wrapper, index);
    }
}

/// What `value` is, if it is a memory, table, global or tag of `state`.
pub(super) fn item_for(state: &State, value: &JsValue) -> Option<(Item, JsObject)> {
    let object = value.as_object()?;
    let index = *state
        .by_wrapper
        .borrow()
        .get(&(object_to_raw(&object) as usize))?;
    Some((item_of(state, index), object))
}

/// Brings the buffers of the memories up to date that have another size than their buffer: a
/// buffer of a fixed length is detached, a resizable one gets the new length. Called at each
/// crossing from Wasm to script: `memory.grow` runs inside Wasm and tells nobody.
pub(super) fn refresh_grown<T: 'static>(state: &State, store: StoreContext<'_, T>) {
    state.buffers.borrow_mut().retain_mut(|buffer| {
        let length = buffer.memory.data_size(&store);
        length == buffer.length || grown(buffer, length)
    });
}

/// What the growth of its memory to `length` bytes does to `buffer`. `false` if it was detached.
fn grown(buffer: &mut Buffer, length: usize) -> bool {
    if !buffer.resizable {
        discard(buffer);
        return false;
    }
    let object = JsArrayBuffer::from_object(buffer.object.clone()).expect("an ArrayBuffer");
    // SAFETY: `length` is the size of the memory, whose bytes are where they were (the module's
    // comment).
    unsafe { object.set_foreign_len(length, &buffer.key) }
        .expect("a resizable buffer, its key and at most its maximum");
    buffer.length = length;
    true
}

fn discard(buffer: &Buffer) {
    JsArrayBuffer::from_object(buffer.object.clone())
        .expect("an ArrayBuffer")
        .discard(&buffer.key)
        .expect("the key that the buffer was made with");
}

/// An exported function of `state`, or null.
pub(super) fn to_func(state: &State, value: &JsValue) -> JsResult<Option<Func>> {
    if value.is_null() {
        return Ok(None);
    }
    value
        .as_object()
        .and_then(|object| {
            let index = *state
                .by_object
                .borrow()
                .get(&(object_to_raw(&object) as usize))?;
            Some(state.exports.borrow()[index].function)
        })
        .map(Some)
        .ok_or_else(|| type_error("not null and not an exported function of this realm"))
}

/// The function object of a function that was read out of the store, or null.
pub(super) fn func_to_js(
    state: &Gc<State>,
    func: Option<Func>,
    context: &mut Context,
) -> JsResult<JsValue> {
    Ok(match func {
        // The index of the function in its module, its name, is not known here.
        Some(func) => export_object(state, func, 0, context)?.into(),
        None => JsValue::null(),
    })
}

fn val_type(kind: ValueKind) -> JsResult<ValType> {
    Ok(match kind {
        ValueKind::I32 => ValType::I32,
        ValueKind::I64 => ValType::I64,
        ValueKind::F32 => ValType::F32,
        ValueKind::F64 => ValType::F64,
        ValueKind::FuncRef => ValType::FUNCREF,
        ValueKind::ExternRef => ValType::EXTERNREF,
        ValueKind::V128 => return Err(type_error("a type that script cannot have")),
    })
}

/// Creates in the store what `make` makes, after its share of the limits is taken.
pub(super) fn create<T>(
    state: &Gc<State>,
    (memories, tables, globals): (usize, usize, usize),
    make: impl FnOnce(&mut wasmtime::StoreContextMut<'_, super::Limits>) -> wasmtime::Result<T>,
) -> JsResult<T> {
    State::with_store(state, |mut store| {
        let before = store.data().taken();
        if !store.data_mut().take_objects(memories, tables, globals) {
            return Err(range_error("too many memories, tables or globals"));
        }
        make(&mut store).map_err(|error| {
            store.data_mut().give_back(before);
            no_room(&error).unwrap_or_else(|| range_error(&format!("{error:#}")))
        })
    })?
}

pub(super) fn new_global(state: &Gc<State>, ty: GlobalType, value: &Crossing) -> JsResult<Global> {
    create(state, (0, 0, 1), |store| {
        let mut scope = RootScope::new(store);
        let value = value.root(state, &mut scope)?;
        Global::new(&mut scope, ty, value)
    })
}

/// The reference that `value` is, for a table.
fn reference(value: Val) -> wasmtime::Result<Ref> {
    Ok(match value {
        Val::FuncRef(func) => Ref::Func(func),
        Val::ExternRef(reference) => Ref::Extern(reference),
        _ => wasmtime::bail!("a table cannot have a value of this type"),
    })
}

/// What a table of `element` gets from `value`, and from none: the type's default, which is
/// `undefined` for `externref`.
fn element_of(
    state: &Gc<State>,
    element: &RefType,
    value: Option<JsValue>,
    context: &mut Context,
) -> JsResult<Crossing> {
    let ty = ValType::Ref(element.clone());
    let value = value.unwrap_or_else(|| {
        if matches!(element.heap_type().top(), wasmtime::HeapType::Extern) {
            JsValue::undefined()
        } else {
            JsValue::null()
        }
    });
    to_crossing(state, &value, &ty, context)
}

pub(super) fn give(cx: &mut JSContext, value: JsResult<JsValue>) -> Result<JSVal, ()> {
    let value = pend(cx, value)?;
    Ok(to_jsval(cx, &value).expect("every value has a `JSVal`"))
}

/// `new WebAssembly.Memory`: a handle. The sizes are in pages.
///
/// # Errors
/// A `RangeError` for sizes that are no sizes of a memory, or over the limits.
#[expect(
    clippy::result_unit_err,
    reason = "the exception is pending on the context"
)]
pub fn memory_new(
    cx: &mut JSContext,
    initial: u32,
    maximum: Option<u32>,
) -> Result<*mut JSObject, ()> {
    let context = cx.boa_context();
    let made = (|| {
        if maximum.is_some_and(|maximum| maximum < initial) {
            return Err(range_error("the initial size is over the maximum"));
        }
        if initial > MOST_PAGES || maximum.is_some_and(|maximum| maximum > MOST_PAGES) {
            return Err(range_error("a memory has at most 65536 pages"));
        }
        let state = State::of(context);
        let memory = create(&state, (1, 0, 0), |store| {
            Memory::new(store, MemoryType::new(initial, maximum))
        })?;
        Ok(object_to_raw(&add(&state, Item::Memory(memory))))
    })();
    pend(cx, made)
}

/// `memory.buffer`: the same `ArrayBuffer` until the memory grows, or, after
/// [`memory_resizable_buffer`], until [`memory_fixed_buffer`].
///
/// # Errors
/// If `handle` is no memory's, or the buffer cannot be made.
#[expect(
    clippy::result_unit_err,
    reason = "the exception is pending on the context"
)]
pub fn memory_buffer(cx: &mut JSContext, handle: *mut JSObject) -> Result<*mut JSObject, ()> {
    let buffer = buffer_of(handle, None, cx.boa_context());
    pend(cx, buffer)
}

/// `memory.toFixedLengthBuffer()`: `buffer` if it has a fixed length, and else a new one that
/// has, in place of the resizable one, which is detached.
///
/// # Errors
/// As [`memory_buffer`].
#[expect(
    clippy::result_unit_err,
    reason = "the exception is pending on the context"
)]
pub fn memory_fixed_buffer(cx: &mut JSContext, handle: *mut JSObject) -> Result<*mut JSObject, ()> {
    let buffer = buffer_of(handle, Some(false), cx.boa_context());
    pend(cx, buffer)
}

/// `memory.toResizableBuffer()`: `buffer` if it is resizable, and else a new resizable one, in
/// place of the one of a fixed length, which is detached.
///
/// # Errors
/// A `TypeError` for a memory with no maximum, and else as [`memory_buffer`].
#[expect(
    clippy::result_unit_err,
    reason = "the exception is pending on the context"
)]
pub fn memory_resizable_buffer(
    cx: &mut JSContext,
    handle: *mut JSObject,
) -> Result<*mut JSObject, ()> {
    let buffer = buffer_of(handle, Some(true), cx.boa_context());
    pend(cx, buffer)
}

/// The buffer of the memory of `handle`: the one that there is, if it is as `resizable` asks,
/// and else a new one. With `None` any will do, and a new one has a fixed length.
fn buffer_of(
    handle: *mut JSObject,
    resizable: Option<bool>,
    context: &mut Context,
) -> JsResult<*mut JSObject> {
    let (state, index, memory, handle) = memory_of(handle)?;
    let (start, length, maximum) = State::with_store(&state, |store| {
        refresh_grown(&state, wasmtime::AsContext::as_context(&store));
        (
            memory.data_ptr(&store),
            memory.data_size(&store),
            memory.ty(&store).maximum(),
        )
    })?;
    let held = state
        .buffers
        .borrow()
        .iter()
        .find(|buffer| buffer.index == index)
        .map(|buffer| (object_to_raw(&buffer.object), buffer.resizable));
    let fitting =
        held.filter(|&(_, is_resizable)| resizable.is_none_or(|wanted| wanted == is_resizable));
    if let Some((held, _)) = fitting {
        return Ok(held);
    }
    let resizable = resizable.unwrap_or(false);
    // Before the old buffer is detached: a refusal leaves it as it is.
    let maximum = if resizable {
        Some(maximum.ok_or_else(|| type_error("the memory has no maximum"))? * PAGE)
    } else {
        None
    };
    detach(&state, index);
    let key = JsValue::from(handle);
    let start = NonNull::new(start).unwrap_or(NonNull::dangling());
    // SAFETY: the module's comment. The bytes are good while the store lives, which the key sees
    // to; there is nothing to give back to anyone; and no other buffer of this memory is
    // attached: the one in the list, if any, was detached above.
    let object = unsafe {
        match maximum {
            Some(maximum) => JsArrayBuffer::from_foreign_resizable(
                start,
                length,
                maximum,
                || {},
                resize_memory,
                key.clone(),
                context,
            )?,
            None => JsArrayBuffer::from_foreign(start, length, || {}, key.clone(), context)?,
        }
    };
    let object = JsObject::from(object);
    let pointer = object_to_raw(&object);
    state.buffers.borrow_mut().push(Buffer {
        index,
        memory,
        object,
        key,
        length,
        resizable,
    });
    Ok(pointer)
}

/// Detaches the buffer of the memory at `index`, if there is one.
fn detach(state: &State, index: usize) {
    state.buffers.borrow_mut().retain(|buffer| {
        if buffer.index != index {
            return true;
        }
        discard(buffer);
        false
    });
}

/// `resize` of a resizable buffer, whose key is the memory's handle: the memory grows.
///
/// <https://webassembly.github.io/spec/js-api/#abstract-opdef-hostresizearraybuffer>
fn resize_memory(key: &JsValue, length: u64, _: &mut Context) -> JsResult<()> {
    let handle = key.as_object().expect("the key is a handle");
    let (state, index, memory, _) = memory_of(object_to_raw(&handle))?;
    State::with_store(&state, |mut store| {
        let size = memory.data_size(&store) as u64;
        if length < size || !length.is_multiple_of(PAGE) {
            return Err(range_error("a memory only grows, by whole pages"));
        }
        memory
            .grow(&mut store, (length - size) / PAGE)
            .map_err(|error| range_error(&format!("{error:#}")))?;
        Ok(())
    })??;
    state.buffers.borrow_mut().retain_mut(|buffer| {
        buffer.index != index ||
            grown(
                buffer,
                usize::try_from(length).expect("the memory has that size"),
            )
    });
    Ok(())
}

/// `memory.grow`: the size in pages before. A buffer of a fixed length is detached, also for 0
/// pages; a resizable one gets the new length.
///
/// # Errors
/// A `RangeError` if the memory cannot have that size.
#[expect(
    clippy::result_unit_err,
    reason = "the exception is pending on the context"
)]
pub fn memory_grow(cx: &mut JSContext, handle: *mut JSObject, delta: u32) -> Result<u32, ()> {
    let grown = (|| {
        let (state, index, memory, _) = memory_of(handle)?;
        let (before, length) = State::with_store(&state, |mut store| {
            let before = memory.grow(&mut store, u64::from(delta));
            (before, memory.data_size(&store))
        })?;
        let before = before.map_err(|error| range_error(&format!("{error:#}")))?;
        state
            .buffers
            .borrow_mut()
            .retain_mut(|buffer| buffer.index != index || grown(buffer, length));
        Ok::<_, JsError>(u32::try_from(before).expect("at most 65536 pages"))
    })();
    pend(cx, grown)
}

/// The size of a memory in bytes.
///
/// # Errors
/// If `handle` is no memory's.
#[expect(
    clippy::result_unit_err,
    reason = "the exception is pending on the context"
)]
pub fn memory_size(cx: &mut JSContext, handle: *mut JSObject) -> Result<u64, ()> {
    let size = (|| {
        let (state, _, memory, _) = memory_of(handle)?;
        State::with_store(&state, |store| memory.size(&store) * PAGE)
    })();
    pend(cx, size)
}

/// `new WebAssembly.Table`: a handle. With no `value`, or `undefined`, the elements have the
/// type's default.
///
/// # Errors
/// A `TypeError` for an element type or a value that cannot be, a `RangeError` for sizes.
#[expect(
    clippy::result_unit_err,
    reason = "the exception is pending on the context"
)]
pub fn table_new(
    cx: &mut JSContext,
    element: ValueKind,
    initial: u32,
    maximum: Option<u32>,
    value: Option<JSVal>,
) -> Result<*mut JSObject, ()> {
    // SAFETY: the caller holds the value rooted.
    let value = value
        .map(|value| unsafe { from_jsval(value) })
        .filter(|value| !value.is_undefined());
    let context = cx.boa_context();
    let made = (|| {
        let element = match element {
            ValueKind::FuncRef => RefType::FUNCREF,
            ValueKind::ExternRef => RefType::EXTERNREF,
            _ => return Err(type_error("a table holds references")),
        };
        if maximum.is_some_and(|maximum| maximum < initial) {
            return Err(range_error("the initial size is over the maximum"));
        }
        let state = State::of(context);
        let value = element_of(&state, &element, value, context)?;
        let table = create(&state, (0, 1, 0), |store| {
            let mut scope = RootScope::new(store);
            let value = reference(value.root(&state, &mut scope)?)?;
            Table::new(&mut scope, TableType::new(element, initial, maximum), value)
        })?;
        Ok(object_to_raw(&add(&state, Item::Table(table))))
    })();
    pend(cx, made)
}

/// `table.length`.
///
/// # Errors
/// If `handle` is no table's.
#[expect(
    clippy::result_unit_err,
    reason = "the exception is pending on the context"
)]
pub fn table_length(cx: &mut JSContext, handle: *mut JSObject) -> Result<u32, ()> {
    let length = (|| {
        let (state, table) = table_of(handle)?;
        let size = State::with_store(&state, |store| table.size(&store))?;
        Ok::<_, JsError>(u32::try_from(size).expect("at most the limit of elements"))
    })();
    pend(cx, length)
}

/// `table.get`.
///
/// # Errors
/// A `RangeError` if `index` is out of bounds.
#[expect(
    clippy::result_unit_err,
    reason = "the exception is pending on the context"
)]
pub fn table_get(cx: &mut JSContext, handle: *mut JSObject, index: u32) -> Result<JSVal, ()> {
    let context = cx.boa_context();
    let value = (|| {
        let (state, table) = table_of(handle)?;
        let element = State::with_store(&state, |store| {
            let mut scope = RootScope::new(store);
            table
                .get(&mut scope, u64::from(index))
                .map(|element| Crossing::of(&state, &scope, &element.into()))
        })?;
        let element = element
            .ok_or_else(|| range_error("the index is out of bounds"))?
            .map_err(|error| type_error(&format!("{error:#}")))?;
        element.into_js(&state, context)
    })();
    give(cx, value)
}

/// `table.set`. With no `value`, the type's default.
///
/// # Errors
/// A `TypeError` for a value that cannot be in the table, a `RangeError` for the index.
#[expect(
    clippy::result_unit_err,
    reason = "the exception is pending on the context"
)]
pub fn table_set(
    cx: &mut JSContext,
    handle: *mut JSObject,
    index: u32,
    value: Option<JSVal>,
) -> Result<(), ()> {
    // SAFETY: the caller holds the value rooted.
    let value = value.map(|value| unsafe { from_jsval(value) });
    let context = cx.boa_context();
    let set = (|| {
        let (state, table) = table_of(handle)?;
        let ty = State::with_store(&state, |store| table.ty(&store))?;
        let value = element_of(&state, ty.element(), value, context)?;
        State::with_store(&state, |store| {
            let mut scope = RootScope::new(store);
            if u64::from(index) >= table.size(&scope) {
                return Err(range_error("the index is out of bounds"));
            }
            value
                .root(&state, &mut scope)
                .and_then(reference)
                .and_then(|value| table.set(&mut scope, u64::from(index), value))
                .map_err(|error| {
                    no_room(&error).unwrap_or_else(|| type_error(&format!("{error:#}")))
                })
        })?
    })();
    pend(cx, set)
}

/// `table.grow`: the length before. With no `value`, the new elements have the type's default.
///
/// # Errors
/// A `TypeError` for the value, a `RangeError` if the table cannot have that length.
#[expect(
    clippy::result_unit_err,
    reason = "the exception is pending on the context"
)]
pub fn table_grow(
    cx: &mut JSContext,
    handle: *mut JSObject,
    delta: u32,
    value: Option<JSVal>,
) -> Result<u32, ()> {
    // SAFETY: the caller holds the value rooted.
    let value = value.map(|value| unsafe { from_jsval(value) });
    let context = cx.boa_context();
    let grown = (|| {
        let (state, table) = table_of(handle)?;
        let ty = State::with_store(&state, |store| table.ty(&store))?;
        let value = element_of(&state, ty.element(), value, context)?;
        let before = State::with_store(&state, |store| {
            let mut scope = RootScope::new(store);
            value
                .root(&state, &mut scope)
                .and_then(reference)
                .and_then(|value| table.grow(&mut scope, u64::from(delta), value))
        })?
        .map_err(|error| no_room(&error).unwrap_or_else(|| range_error(&format!("{error:#}"))))?;
        Ok::<_, JsError>(u32::try_from(before).expect("at most the limit of elements"))
    })();
    pend(cx, grown)
}

/// `new WebAssembly.Global`: a handle. With no `value` or `undefined`, the type's default.
///
/// # Errors
/// A `TypeError` for a type or a value that cannot be.
#[expect(
    clippy::result_unit_err,
    reason = "the exception is pending on the context"
)]
pub fn global_new(
    cx: &mut JSContext,
    kind: ValueKind,
    mutable: bool,
    value: JSVal,
) -> Result<*mut JSObject, ()> {
    // SAFETY: the caller holds the value rooted.
    let value = unsafe { from_jsval(value) };
    let context = cx.boa_context();
    let made = (|| {
        let ty = val_type(kind)?;
        let state = State::of(context);
        // The default of `externref` is `undefined`, which its conversion keeps.
        let value = match kind {
            ValueKind::I32 if value.is_undefined() => Crossing::Number(Val::I32(0)),
            ValueKind::I64 if value.is_undefined() => Crossing::Number(Val::I64(0)),
            ValueKind::F32 if value.is_undefined() => Crossing::Number(Val::F32(0)),
            ValueKind::F64 if value.is_undefined() => Crossing::Number(Val::F64(0)),
            ValueKind::FuncRef if value.is_undefined() => Crossing::Func(None),
            _ => to_crossing(&state, &value, &ty, context)?,
        };
        let mutability = if mutable {
            Mutability::Var
        } else {
            Mutability::Const
        };
        let global = new_global(&state, GlobalType::new(ty, mutability), &value)?;
        Ok(object_to_raw(&add(&state, Item::Global(global))))
    })();
    pend(cx, made)
}

/// The value of a global.
///
/// # Errors
/// A `TypeError` for a type that script cannot have.
#[expect(
    clippy::result_unit_err,
    reason = "the exception is pending on the context"
)]
pub fn global_get(cx: &mut JSContext, handle: *mut JSObject) -> Result<JSVal, ()> {
    let context = cx.boa_context();
    let value = (|| {
        let (state, global) = global_of(handle)?;
        let value = State::with_store(&state, |store| {
            let mut scope = RootScope::new(store);
            let value = global.get(&mut scope);
            Crossing::of(&state, &scope, &value)
        })?
        .map_err(|error| type_error(&format!("{error:#}")))?;
        value.into_js(&state, context)
    })();
    give(cx, value)
}

/// Sets the value of a global.
///
/// # Errors
/// A `TypeError` for a global that is not mutable, before the value is looked at, or for a value
/// that cannot be its value.
#[expect(
    clippy::result_unit_err,
    reason = "the exception is pending on the context"
)]
pub fn global_set(cx: &mut JSContext, handle: *mut JSObject, value: JSVal) -> Result<(), ()> {
    // SAFETY: the caller holds the value rooted.
    let value = unsafe { from_jsval(value) };
    let context = cx.boa_context();
    let set = (|| {
        let (state, global) = global_of(handle)?;
        let ty = State::with_store(&state, |store| global.ty(&store))?;
        if ty.mutability() != Mutability::Var {
            return Err(type_error("the global is not mutable"));
        }
        let value = to_crossing(&state, &value, ty.content(), context)?;
        State::with_store(&state, |store| {
            let mut scope = RootScope::new(store);
            value
                .root(&state, &mut scope)
                .and_then(|value| global.set(&mut scope, value))
                .map_err(|error| {
                    no_room(&error).unwrap_or_else(|| type_error(&format!("{error:#}")))
                })
        })?
    })();
    pend(cx, set)
}

/// Whether `item` may be linked to an import of type `wanted`, as the standard matches them.
pub(super) fn matches<T: 'static>(
    store: StoreContext<'_, T>,
    item: Item,
    wanted: &ExternType,
) -> bool {
    let fits = |maximum: Option<u64>, wanted: Option<u64>| {
        wanted.is_none_or(|wanted| maximum.is_some_and(|maximum| maximum <= wanted))
    };
    match (item, wanted) {
        (Item::Memory(memory), ExternType::Memory(wanted)) => {
            let has = memory.ty(&store);
            has.is_64() == wanted.is_64() &&
                memory.size(&store) >= wanted.minimum() &&
                fits(has.maximum(), wanted.maximum())
        },
        (Item::Table(table), ExternType::Table(wanted)) => {
            let has = table.ty(&store);
            has.element().matches(wanted.element()) &&
                wanted.element().matches(has.element()) &&
                table.size(&store) >= wanted.minimum() &&
                fits(has.maximum(), wanted.maximum())
        },
        (Item::Global(global), ExternType::Global(wanted)) => {
            let has = global.ty(&store);
            // A constant may be of a narrower type than the import asks for.
            has.mutability() == wanted.mutability() &&
                has.content().matches(wanted.content()) &&
                (has.mutability() == Mutability::Const ||
                    wanted.content().matches(has.content()))
        },
        (Item::Tag(tag), ExternType::Tag(wanted)) => {
            let has = tag.ty(&store);
            super::same_signature(has.ty(), wanted.ty())
        },
        _ => false,
    }
}

impl From<Item> for Extern {
    fn from(item: Item) -> Extern {
        match item {
            Item::Memory(memory) => memory.into(),
            Item::Table(table) => table.into(),
            Item::Global(global) => global.into(),
            Item::Tag(tag) => tag.into(),
        }
    }
}
