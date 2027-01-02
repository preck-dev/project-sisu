// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! [`KeptValue`]: a value of a script that a DOM object keeps.

#[cfg(all(feature = "boa", not(feature = "spidermonkey")))]
use std::cell::Cell;

use js::context::JSContext;
#[cfg(all(feature = "boa", not(feature = "spidermonkey")))]
use js::dom::PAGE_WORLD;
use js::jsapi::Heap;
use js::jsval::JSVal;
use js::rust::{HandleValue, MutableHandleValue};

#[cfg(all(feature = "boa", not(feature = "spidermonkey")))]
use crate::boa::isolated_world;
use crate::dom::bindings::reflector::DomGlobal;

/// A value that a script gave to a DOM object, which keeps it and gives it back (`CustomEvent.detail`). It is used in
/// place of a bare `Heap<JSVal>`.
///
/// It remembers the world that the value is of: the page's, or an isolated world's (the scripts of an extension,
/// `docs/design/extensions.md`, row 2 of section 2.3). An object of one world must not reach another, because its
/// constructor leads to the global object of its own. So another world is given a structured clone
/// ([`KeptValue::get_or_clone`]) or `null` ([`KeptValue::get_or_null`]). A value that is no object is given as it is.
///
/// On SpiderMonkey there are no isolated worlds, and it is the value alone.
#[derive(JSTraceable, MallocSizeOf)]
#[cfg_attr(crown, crown::unrooted_must_root_lint::must_root)]
pub(crate) struct KeptValue {
    #[ignore_malloc_size_of = "Defined in rust-mozjs"]
    value: Heap<JSVal>,
    #[cfg(all(feature = "boa", not(feature = "spidermonkey")))]
    world: Cell<u32>,
}

impl KeptValue {
    /// `undefined`. The value is [`set`](KeptValue::set) when the DOM object has its place in memory.
    pub(crate) fn new() -> KeptValue {
        KeptValue {
            value: Heap::default(),
            #[cfg(all(feature = "boa", not(feature = "spidermonkey")))]
            world: Cell::new(PAGE_WORLD),
        }
    }

    /// Keeps `value`, which must be of the world that is running.
    #[cfg_attr(feature = "spidermonkey", expect(unused_variables))]
    pub(crate) fn set(&self, cx: &mut JSContext, value: HandleValue) {
        #[cfg(all(feature = "boa", not(feature = "spidermonkey")))]
        self.world.set(isolated_world::current(cx));
        self.value.set(value.get());
    }

    /// Gives the value to the world that is running: a structured clone if it is an object of another world, and `null`
    /// if that cannot be cloned. As in Blink, the clone is a new one each time.
    ///
    /// `owner` is the DOM object that keeps the value. Getters of the value run, in the value's own world.
    #[cfg_attr(feature = "spidermonkey", expect(unused_variables))]
    pub(crate) fn get_or_clone(
        &self,
        cx: &mut JSContext,
        owner: &impl DomGlobal,
        mut retval: MutableHandleValue,
    ) {
        #[cfg(all(feature = "boa", not(feature = "spidermonkey")))]
        if self.is_kept_from(cx) {
            rooted!(&in(cx) let value = self.value.get());
            let global = owner.global();
            isolated_world::clone_from(cx, &global, self.world.get(), value.handle(), retval);
            return;
        }
        retval.set(self.value.get());
    }

    /// Gives the value to the world that is running, or `null` if it is an object of another world. For errors, which
    /// say what another world was doing.
    #[cfg_attr(feature = "spidermonkey", expect(unused_variables))]
    pub(crate) fn get_or_null(&self, cx: &mut JSContext, mut retval: MutableHandleValue) {
        #[cfg(all(feature = "boa", not(feature = "spidermonkey")))]
        if self.is_kept_from(cx) {
            retval.set(js::jsval::NullValue());
            return;
        }
        retval.set(self.value.get());
    }

    /// Whether the world that is running may not have the value itself.
    #[cfg(all(feature = "boa", not(feature = "spidermonkey")))]
    fn is_kept_from(&self, cx: &mut JSContext) -> bool {
        self.value.get().is_object() && self.world.get() != isolated_world::current(cx)
    }
}
