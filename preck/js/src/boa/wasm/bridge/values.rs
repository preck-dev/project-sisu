// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The values that cross between script and Wasm, `externref` among them.
//!
//! A value of script cannot go into Wasmtime's `ExternRef`, which wants `Send + Sync`. The state
//! of the realm holds it, where Boa's collector traces it, and Wasmtime holds its number. When
//! Wasmtime's collector drops the reference, the number is given back, and the value goes at the
//! next reference that is made. That collector keeps what was passed into Wasm until it runs,
//! and by itself runs only when its heap is full, so it is run here ([`Externals::collect`]).
//!
//! A reference of Wasmtime is good only inside a root scope. So what script gave is converted
//! first ([`to_crossing`], which may run script), and rooted where it is used ([`Crossing::root`]).

use std::cell::Cell;
use std::sync::{Arc, Mutex, PoisonError};

use boa_engine::{Context, JsResult, JsValue};
use boa_gc::{Gc, GcRefCell};
use wasmtime::{AsContext, AsContextMut, ExternRef, Func, HeapType, Val, ValType};

use super::objects::{func_to_js, range_error, to_func, type_error};
use super::{State, to_js, to_wasm};
use crate::boa::wasm::limits::met;

/// The fewest references that are made between two collections.
const COLLECT_AFTER: usize = 128;

/// The values that Wasm holds references to.
#[derive(Default, boa_gc::Trace, boa_gc::Finalize)]
pub(super) struct Externals {
    values: GcRefCell<Vec<Option<JsValue>>>,
    /// The numbers that can be used again.
    #[unsafe_ignore_trace]
    unused: std::cell::RefCell<Vec<usize>>,
    /// The numbers of the references that Wasmtime has dropped. Not the values themselves: the
    /// drop may come from the store's own end, while Boa's collector sweeps.
    #[unsafe_ignore_trace]
    dropped: Arc<Mutex<Vec<usize>>>,
    /// The references made since the last collection.
    #[unsafe_ignore_trace]
    made: Cell<usize>,
    /// The references that the last collection left.
    #[unsafe_ignore_trace]
    kept: Cell<usize>,
}

/// What an `ExternRef` holds.
pub(super) struct Held {
    number: usize,
    dropped: Arc<Mutex<Vec<usize>>>,
}

impl Drop for Held {
    fn drop(&mut self) {
        self.dropped
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(self.number);
    }
}

impl Externals {
    /// Runs Wasmtime's collector if as many references were made since its last run as that
    /// run left. So the values that Wasm has let go of are at most about as many as those it
    /// holds, and a collection, which looks at all of those, costs each reference the same.
    fn collect(&self, mut store: impl AsContextMut) -> wasmtime::Result<()> {
        if self.made.get() < self.kept.get().max(COLLECT_AFTER) {
            return Ok(());
        }
        store.as_context_mut().gc(None)?;
        self.give_back();
        self.made.set(0);
        self.kept
            .set(self.values.borrow().len() - self.unused.borrow().len());
        Ok(())
    }

    /// Gives back the values and the numbers of the references that Wasmtime has dropped.
    fn give_back(&self) {
        let mut values = self.values.borrow_mut();
        let mut unused = self.unused.borrow_mut();
        for number in self
            .dropped
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .drain(..)
        {
            values[number] = None;
            unused.push(number);
        }
    }

    fn hold(&self, value: JsValue) -> Held {
        self.give_back();
        self.made.set(self.made.get() + 1);
        let mut values = self.values.borrow_mut();
        let mut unused = self.unused.borrow_mut();
        let number = unused.pop().unwrap_or_else(|| {
            values.push(None);
            values.len() - 1
        });
        values[number] = Some(value);
        Held {
            number,
            dropped: self.dropped.clone(),
        }
    }
}

/// A value between the two engines, with no reference of Wasmtime in it.
pub(super) enum Crossing {
    Number(Val),
    Func(Option<Func>),
    /// `null` is the null reference.
    Extern(JsValue),
}

impl Crossing {
    /// What `value` of the store is. It is read inside the root scope that has it.
    pub(super) fn of(
        state: &State,
        store: impl AsContext,
        value: &Val,
    ) -> wasmtime::Result<Crossing> {
        Ok(match value {
            Val::FuncRef(func) => Crossing::Func(*func),
            Val::ExternRef(None) => Crossing::Extern(JsValue::null()),
            Val::ExternRef(Some(reference)) => {
                let number = reference
                    .data(store.as_context())?
                    .and_then(|data| data.downcast_ref::<Held>())
                    .map(|held| held.number)
                    .ok_or_else(|| wasmtime::format_err!("a reference that script did not give"))?;
                let held = state.externals.values.borrow()[number].clone();
                Crossing::Extern(held.expect("a value is held while its reference lives"))
            },
            Val::I32(_) | Val::I64(_) | Val::F32(_) | Val::F64(_) => Crossing::Number(*value),
            _ => wasmtime::bail!("a value of this type cannot cross into JavaScript"),
        })
    }

    /// The value of Wasm, rooted in the scope of `store`.
    pub(super) fn root(
        &self,
        state: &State,
        mut store: impl AsContextMut,
    ) -> wasmtime::Result<Val> {
        Ok(match self {
            Crossing::Number(value) => *value,
            Crossing::Func(func) => Val::FuncRef(*func),
            Crossing::Extern(value) if value.is_null() => Val::ExternRef(None),
            Crossing::Extern(value) => {
                state.externals.collect(&mut store)?;
                let held = state.externals.hold(value.clone());
                Val::ExternRef(Some(ExternRef::new(store, held)?))
            },
        })
    }

    /// The value of script.
    pub(super) fn into_js(self, state: &Gc<State>, context: &mut Context) -> JsResult<JsValue> {
        match self {
            Crossing::Number(value) => to_js(&value),
            Crossing::Func(func) => func_to_js(state, func, context),
            Crossing::Extern(value) => Ok(value),
        }
    }
}

/// Converts `value` to the type `ty`. Runs script (`valueOf`).
pub(super) fn to_crossing(
    state: &Gc<State>,
    value: &JsValue,
    ty: &ValType,
    context: &mut Context,
) -> JsResult<Crossing> {
    let ValType::Ref(reference) = ty else {
        return to_wasm(value, ty, context).map(Crossing::Number);
    };
    let wrong = || type_error(&format!("not a value of type {ty}"));
    if value.is_null() && !reference.is_nullable() {
        return Err(wrong());
    }
    Ok(match reference.heap_type() {
        HeapType::Extern => Crossing::Extern(value.clone()),
        HeapType::NoExtern if value.is_null() => Crossing::Extern(JsValue::null()),
        HeapType::Func => Crossing::Func(to_func(state, value)?),
        HeapType::NoFunc if value.is_null() => Crossing::Func(None),
        HeapType::ConcreteFunc(wanted) => {
            let func = to_func(state, value)?;
            if let Some(func) = func {
                let has = State::with_store(state, |store| func.ty(&store))?;
                if !has.matches(wanted) {
                    return Err(wrong());
                }
            }
            Crossing::Func(func)
        },
        _ => return Err(wrong()),
    })
}

/// The error of a reference that the heap of references has no room for.
pub(super) fn no_room(error: &wasmtime::Error) -> Option<boa_engine::JsError> {
    if error.is::<wasmtime::GcHeapOutOfMemory<Held>>() {
        met("the heap of references");
        Some(range_error("too many references to values of script"))
    } else if error.is::<wasmtime::GcHeapOutOfMemory<()>>() {
        // Wasm's own `throw`, which may hold no value of script.
        met("the heap of references");
        Some(range_error("the heap of references is full"))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_number_of_a_dropped_reference_is_used_again() {
        let externals = Externals::default();
        let first = externals.hold(JsValue::from(1));
        let second = externals.hold(JsValue::from(2));
        assert_eq!((first.number, second.number), (0, 1));
        drop(first);
        let third = externals.hold(JsValue::from(3));
        assert_eq!(third.number, 0);
        assert_eq!(externals.values.borrow().len(), 2);
    }
}
