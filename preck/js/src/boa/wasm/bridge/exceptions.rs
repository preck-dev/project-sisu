// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Tags and exceptions (`docs/design/boa-swap/milestone-8.md`, section 6a).
//!
//! An exception of script's holds its tag and its values as JavaScript values, not a reference
//! of Wasmtime's: script cannot keep anything in the heap of references alive. One is made in
//! that heap each time it is thrown into Wasm, and read back when it leaves. What a host
//! function threw is remembered by its entry, so that it leaves Wasm as the value it was.

use boa_engine::{Context, JsData, JsError, JsObject, JsResult, JsValue};
use boa_gc::{Finalize, Gc, Trace};
use wasmtime::{
    AsContext, AsContextMut, Caller, ExnRef, ExnRefPre, ExnType, FuncType, OwnedRooted, RootScope,
    Rooted, StoreContextMut, Tag, TagType, ThrownException, ValType,
};

use super::objects::{Item, add, create, give, object_at, pend, range_error, resolve, type_error};
use super::values::{Crossing, to_crossing};
use super::{FRAMES, Lent, State};
use crate::boa::context::{JSContext, in_native_function};
use crate::boa::dom::ContextAccess;
use crate::boa::jsapi::JSObject;
use crate::boa::jsval::JSVal;
use crate::boa::object::object_to_raw;
use crate::boa::value::from_jsval;
use crate::boa::wasm::limits::Limits;
use crate::boa::wasm::{ValueKind, engine};

/// How many of the exceptions that host functions threw an entry remembers. A loop in Wasm may
/// catch any number of them.
const CARRIED: usize = 16;

/// The values that a tag of script's may have, as many as a type of a module's may. Each tag
/// stays in the store.
const TAG_PARAMETERS: usize = 1_000;

/// What an exception object of script's stands for.
#[derive(Trace, Finalize, JsData)]
struct Exception {
    state: Gc<State>,
    #[unsafe_ignore_trace]
    tag: Tag,
    /// `None` for a value that cannot cross into script.
    payload: Vec<Option<JsValue>>,
}

/// An exception that a host function threw, as its entry remembers it.
pub(super) struct Carried {
    exception: OwnedRooted<ExnRef>,
    error: JsError,
}

/// What left Wasm uncaught.
pub(super) enum Left {
    /// What a host function of the entry threw, as it was.
    Same(JsError),
    /// The value of an exception with the tag for values of script.
    Value(Crossing),
    /// An exception of another tag, with its values.
    Exception(Tag, Vec<Option<Crossing>>),
}

/// The tag of the values that script throws into Wasm: `WebAssembly.JSTag`.
fn js_tag_in(state: &State, store: impl AsContextMut) -> wasmtime::Result<Tag> {
    if let Some(index) = state.js_tag.get() {
        let Item::Tag(tag) = state.items.borrow()[index] else {
            unreachable!("the place of a tag");
        };
        return Ok(tag);
    }
    let ty = FuncType::new(engine(), [ValType::EXTERNREF], []);
    let tag = Tag::new(store, &TagType::new(ty))?;
    let index = state.items.borrow().len();
    state.items.borrow_mut().push(Item::Tag(tag));
    state.js_tag.set(Some(index));
    Ok(tag)
}

/// The object of `WebAssembly.JSTag` of the current realm: the same one each time.
///
/// # Errors
/// If the tag or its object cannot be made.
#[expect(
    clippy::result_unit_err,
    reason = "the exception is pending on the context"
)]
pub fn js_tag(cx: &mut JSContext) -> Result<*mut JSObject, ()> {
    let context = cx.boa_context();
    let object = (|| {
        let state = State::of(context);
        if let Some(object) = state.js_tag_object.borrow().as_ref() {
            return Ok(object_to_raw(object));
        }
        State::with_store(&state, |mut store| js_tag_in(&state, &mut store))?
            .map_err(|error| range_error(&format!("{error:#}")))?;
        let index = state.js_tag.get().expect("made above");
        let handle = super::objects::handle_of(&state, index);
        let object = super::objects::wrap(&handle, context)?;
        state.js_tag_object.borrow_mut().replace(object.clone());
        Ok::<_, JsError>(object_to_raw(&object))
    })();
    pend(cx, object)
}

/// `new WebAssembly.Tag`: a handle.
///
/// # Errors
/// A `TypeError` for more than 1,000 values, a `RangeError` if the realm has too many objects
/// in its store.
#[expect(
    clippy::result_unit_err,
    reason = "the exception is pending on the context"
)]
pub fn tag_new(cx: &mut JSContext, parameters: &[ValueKind]) -> Result<*mut JSObject, ()> {
    let context = cx.boa_context();
    let made = (|| {
        if parameters.len() > TAG_PARAMETERS {
            return Err(type_error("a tag has at most 1,000 values"));
        }
        let parameters: Vec<ValType> = parameters
            .iter()
            .map(|kind| match kind {
                ValueKind::I32 => ValType::I32,
                ValueKind::I64 => ValType::I64,
                ValueKind::F32 => ValType::F32,
                ValueKind::F64 => ValType::F64,
                ValueKind::V128 => ValType::V128,
                ValueKind::ExternRef => ValType::EXTERNREF,
                ValueKind::FuncRef => ValType::FUNCREF,
            })
            .collect();
        let state = State::of(context);
        // It stays in the store, as a global does, and is counted as one.
        let tag = create(&state, (0, 0, 1), |store| {
            let ty = FuncType::new(engine(), parameters, []);
            Tag::new(store, &TagType::new(ty))
        })?;
        Ok(object_to_raw(&add(&state, Item::Tag(tag))))
    })();
    pend(cx, made)
}

fn tag_of(handle: *mut JSObject) -> JsResult<(Gc<State>, Tag)> {
    let (state, index, _) = resolve(handle)?;
    let item = state.items.borrow()[index];
    match item {
        Item::Tag(tag) => Ok((state, tag)),
        _ => Err(type_error("not a Tag")),
    }
}

/// A new handle of an exception.
fn new_handle(state: &Gc<State>, tag: Tag, payload: Vec<Option<JsValue>>) -> JsObject {
    JsObject::from_proto_and_data(
        None,
        Exception {
            state: state.clone(),
            tag,
            payload,
        },
    )
}

/// `new WebAssembly.Exception`: a handle, which [`exception_bind`] ties to its object.
///
/// # Errors
/// A `TypeError` for `JSTag`, for another number of values than the tag has, and for a value
/// that is not of its type.
#[expect(
    clippy::result_unit_err,
    reason = "the exception is pending on the context"
)]
pub fn exception_new(
    cx: &mut JSContext,
    tag: *mut JSObject,
    payload: &[JSVal],
) -> Result<*mut JSObject, ()> {
    // SAFETY: the caller holds the values rooted.
    let payload: Vec<JsValue> = payload
        .iter()
        .map(|value| unsafe { from_jsval(*value) })
        .collect();
    let context = cx.boa_context();
    let made = (|| {
        let (state, tag) = tag_of(tag)?;
        let js_tag = state.js_tag.get();
        let (ty, is_js_tag) = State::with_store(&state, |store| {
            let is_js_tag = js_tag.is_some_and(|index| {
                matches!(state.items.borrow()[index], Item::Tag(other)
                    if Tag::eq(&tag, &other, &store))
            });
            (tag.ty(&store), is_js_tag)
        })?;
        if is_js_tag {
            return Err(type_error("an exception of JSTag cannot be made"));
        }
        let types: Vec<ValType> = ty.ty().params().collect();
        if types.len() != payload.len() {
            return Err(type_error("the tag has another number of values"));
        }
        let values = payload
            .iter()
            .zip(&types)
            .map(|(value, ty)| {
                let value = to_crossing(&state, value, ty, context)?;
                value.into_js(&state, context).map(Some)
            })
            .collect::<JsResult<Vec<_>>>()?;
        // Nothing holds the handle: the caller roots it before anything allocates.
        Ok(object_to_raw(&new_handle(&state, tag, values)))
    })();
    pend(cx, made)
}

/// Says that `wrapper` is the object that script has for the exception `handle`.
///
/// # Errors
/// If `handle` is no exception's.
#[expect(
    clippy::result_unit_err,
    reason = "the exception is pending on the context"
)]
pub fn exception_bind(
    cx: &mut JSContext,
    handle: *mut JSObject,
    wrapper: *mut JSObject,
) -> Result<(), ()> {
    let context = cx.boa_context();
    let bound = (|| {
        let (handle, wrapper) = (object_at(handle)?, object_at(wrapper)?);
        let state = exception_of(&handle)?.0;
        state
            .exceptions
            .set(&wrapper, handle.into(), context)
            .map(drop)
    })();
    pend(cx, bound)
}

type Parts = (Gc<State>, Tag, Vec<Option<JsValue>>);

fn exception_of(handle: &JsObject) -> JsResult<Parts> {
    let exception = handle
        .downcast_ref::<Exception>()
        .ok_or_else(|| type_error("not an Exception"))?;
    Ok((
        exception.state.clone(),
        exception.tag,
        exception.payload.clone(),
    ))
}

/// The values of the exception `handle`, if `tag` is its tag.
fn matching(handle: *mut JSObject, tag: *mut JSObject) -> JsResult<Option<Vec<Option<JsValue>>>> {
    let (state, own, payload) = exception_of(&object_at(handle)?)?;
    let (other_state, tag) = tag_of(tag)?;
    if !Gc::ptr_eq(&state, &other_state) {
        return Ok(None);
    }
    let same = State::with_store(&state, |store| Tag::eq(&own, &tag, &store))?;
    Ok(same.then_some(payload))
}

/// `exception.is(tag)`.
///
/// # Errors
/// If `handle` is no exception's or `tag` no tag's.
#[expect(
    clippy::result_unit_err,
    reason = "the exception is pending on the context"
)]
pub fn exception_is(
    cx: &mut JSContext,
    handle: *mut JSObject,
    tag: *mut JSObject,
) -> Result<bool, ()> {
    let is = matching(handle, tag).map(|payload| payload.is_some());
    pend(cx, is)
}

/// `exception.getArg(tag, index)`.
///
/// # Errors
/// A `TypeError` for another tag or a value that cannot cross into script, a `RangeError` for
/// the index.
#[expect(
    clippy::result_unit_err,
    reason = "the exception is pending on the context"
)]
pub fn exception_get_arg(
    cx: &mut JSContext,
    handle: *mut JSObject,
    tag: *mut JSObject,
    index: u32,
) -> Result<JSVal, ()> {
    let value = (|| {
        let payload =
            matching(handle, tag)?.ok_or_else(|| type_error("the exception is not of this tag"))?;
        payload
            .get(index as usize)
            .ok_or_else(|| range_error("the index is out of bounds"))?
            .clone()
            .ok_or_else(|| type_error("a value of this type cannot cross into JavaScript"))
    })();
    give(cx, value)
}

/// Throws `error` of a host function into the Wasm that called it, as an exception that Wasm
/// can catch. `None` if it cannot be one: the heap of references has no room.
pub(super) fn throw(
    state: &Gc<State>,
    caller: &mut Caller<'_, Limits>,
    error: &JsError,
    context: &mut Context,
) -> Option<wasmtime::Error> {
    let value = error.clone().into_opaque(context).ok()?;
    let exception = value.as_object().and_then(|object| {
        if let Ok(parts) = exception_of(&object) {
            return Some(parts);
        }
        let handle = state.exceptions.get(&object, context).ok()?.as_object()?;
        exception_of(&handle).ok()
    });
    // One whose tag is of another store is a value like any other.
    let own = exception.filter(|(owner, _, payload)| {
        Gc::ptr_eq(owner, state) && payload.iter().all(Option::is_some)
    });
    let (tag, payload) = match own {
        Some((_, tag, payload)) => (tag, payload.into_iter().flatten().collect()),
        None => (js_tag_in(state, &mut *caller).ok()?, vec![value.clone()]),
    };
    let ty = tag.ty(&*caller);
    let types: Vec<ValType> = ty.ty().params().collect();
    let crossing = {
        // The conversion of a function looks its type up in the store.
        let _lent = Lent::new(caller);
        payload
            .iter()
            .zip(&types)
            .map(|(value, ty)| to_crossing(state, value, ty, context))
            .collect::<JsResult<Vec<_>>>()
            .ok()?
    };
    // A native error has become the object that Wasm sees: that one is what comes out again.
    let error = match error.as_opaque() {
        Some(_) => error.clone(),
        None => JsError::from_opaque(value),
    };
    let mut scope = RootScope::new(&mut *caller);
    let fields = crossing
        .iter()
        .map(|value| value.root(state, &mut scope))
        .collect::<wasmtime::Result<Vec<_>>>()
        .ok()?;
    let ty = ExnType::from_tag_type(&ty).ok()?;
    let allocator = ExnRefPre::new(&mut scope, ty);
    let exception = ExnRef::new(&mut scope, &allocator, &tag, &fields).ok()?;
    let kept = exception.to_owned_rooted(&mut scope).ok()?;
    FRAMES.with_borrow_mut(|frames| {
        let carried = &mut frames.last_mut()?.carried;
        if carried.len() == CARRIED {
            carried.remove(0);
        }
        carried.push(Carried {
            exception: kept,
            error,
        });
        Some(())
    })?;
    // Only a `ThrownException` may leave as it is (`instantiate` keeps the instance for it).
    // The caller makes any other error one of the entry's.
    scope
        .as_context_mut()
        .throw::<()>(exception)
        .err()
        .filter(|error| error.is::<ThrownException>())
}

/// Takes the exception that left Wasm out of the store. Called inside the entry.
pub(super) fn take(state: &State, store: StoreContextMut<'_, Limits>) -> Option<Left> {
    let mut scope = RootScope::new(store);
    let exception: Rooted<ExnRef> = scope.as_context_mut().take_pending_exception()?;
    let same = FRAMES.with_borrow(|frames| {
        frames
            .last()?
            .carried
            .iter()
            .rev()
            .find(|carried| Rooted::ref_eq(&scope, &carried.exception, &exception).unwrap_or(false))
            .map(|carried| carried.error.clone())
    });
    if let Some(error) = same {
        return Some(Left::Same(error));
    }
    let tag = exception.tag(&mut scope).ok()?;
    let fields: Vec<_> = exception.fields(scope.as_context_mut()).ok()?.collect();
    let mut values: Vec<_> = fields
        .iter()
        .map(|value| Crossing::of(state, scope.as_context(), value).ok())
        .collect();
    let for_values = state.js_tag.get().is_some_and(|index| {
        matches!(state.items.borrow()[index], Item::Tag(other)
            if Tag::eq(&tag, &other, &scope))
    });
    Some(match values.first_mut() {
        Some(value) if for_values => Left::Value(value.take()?),
        _ => Left::Exception(tag, values),
    })
}

impl Left {
    /// What script catches.
    pub(super) fn into_error(self, state: &Gc<State>, context: &mut Context) -> JsError {
        let error = (|| -> JsResult<JsError> {
            Ok(match self {
                Left::Same(error) => error,
                Left::Value(value) => JsError::from_opaque(value.into_js(state, context)?),
                Left::Exception(tag, values) => {
                    let payload = values
                        .into_iter()
                        .map(|value| value.map(|value| value.into_js(state, context)).transpose())
                        .collect::<JsResult<Vec<_>>>()?;
                    let handle = new_handle(state, tag, payload);
                    let object = match super::objects::EXCEPTION_WRAP.get() {
                        Some(make) => {
                            let pointer = object_to_raw(&handle);
                            object_at(in_native_function(context, |cx| make(cx, pointer))?)?
                        },
                        None => handle,
                    };
                    JsError::from_opaque(object.into())
                },
            })
        })();
        error.unwrap_or_else(|error: JsError| error)
    }
}
