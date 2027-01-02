// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The interfaces that a global object gets when a script first names them (issue 2679,
//! `docs/design/boa-swap/late-interfaces.md`).
//!
//! A new realm makes no interface for its global object. [`defer_interfaces`] gives the object the internal methods of
//! `boa_engine::object::late_names`: a name that the object does not have is looked up in the table of the binding
//! generator ([`LateInterfaces`]), and the interface is made before the script gets its answer. An interface is also
//! made when one of its objects is first wrapped, or a descendant of it, as its prototype object is missing then
//! (`GetProtoObject` of the generated glue).
//!
//! **A name is asked for once.** The world remembers the names that were asked for and those that were defined with
//! another one (an alias, a factory function) or for a wrapper, so a name that a script deletes stays gone, and what a
//! script puts in its place stays.
//!
//! What a script could change before an interface is made is taken with the realm: the functions of
//! `%Array.prototype%` that the prototype objects of some interfaces share (`js::dom::interface`).

use std::cell::{Cell, RefCell};
use std::collections::HashSet;

use boa_engine::object::JsObject;
use boa_engine::object::late_names::{self, LateNames};
use boa_engine::{Context, JsString};

use super::world::{ContextAccess, WorldData, world_exposure};
use super::wrap::with_own_realm;
use crate::boa::context::{JSContext, in_native_function};
use crate::boa::gc::HandleObject;
use crate::boa::interop::object_to_pointer;
use crate::boa::realm::AutoRealm;

/// The table of the interfaces that a global object can have, by the names that script finds them by. The generated
/// one is a perfect hash, so a name comes back as the table's own.
pub struct LateInterfaces {
    /// The name as the table has it, if it has it.
    pub find: fn(&[u8]) -> Option<&'static [u8]>,
    /// Every name.
    pub names: fn() -> Vec<&'static [u8]>,
    /// Whether the interface of this name of the table is exposed in the global of the current realm.
    pub enabled: fn(&mut JSContext, HandleObject, &'static [u8]) -> bool,
    /// Defines the interface of this name of the table on the global, if it is exposed there and was not made yet.
    pub define: fn(&mut JSContext, HandleObject, &'static [u8]),
    /// Makes the objects of the interface with this prototype id, if they were not made yet, also of one that has no
    /// name or is not exposed: for a wrapper.
    pub make_prototype: fn(&mut JSContext, HandleObject, u16),
    /// The bit of a window in the exposure of a world (`set_world_exposure`).
    pub window: u32,
}

/// What a world knows of the interfaces that it can still get.
pub(super) struct Waiting {
    interfaces: &'static LateInterfaces,
    /// The names that are not waiting any more.
    asked: RefCell<HashSet<&'static [u8]>>,
}

impl Waiting {
    /// The name as the table has it, if it is waiting.
    fn find(&self, name: &[u8]) -> Option<&'static [u8]> {
        let name = (self.interfaces.find)(name)?;
        (!self.asked.borrow().contains(name)).then_some(name)
    }

    /// Whether `name`, one of the table, was still waiting. It is not any more.
    fn ask(&self, name: &'static [u8]) -> bool {
        self.asked.borrow_mut().insert(name)
    }
}

thread_local! {
    /// The first letters of the names in the tables of this thread, a bit for each: most names that a page looks up
    /// begin with another one.
    static FIRST_LETTERS: Cell<u128> = const { Cell::new(0) };
}

/// Has the interfaces of `interfaces` defined on `global`, the global object of the current realm, when they are first
/// named.
///
/// # Panics
/// If the current realm is not a world, or has such a table already.
pub fn defer_interfaces(
    cx: &mut JSContext,
    global: &JsObject,
    interfaces: &'static LateInterfaces,
) {
    let letters = (interfaces.names)()
        .iter()
        .filter_map(|name| name.first())
        .fold(0, |letters, first| letters | bit(u16::from(*first)));
    FIRST_LETTERS.set(FIRST_LETTERS.get() | letters);
    let waiting = Waiting {
        interfaces,
        asked: RefCell::default(),
    };
    {
        let host = cx.boa_context().realm().host_defined();
        let world = host
            .get::<WorldData>()
            .expect("the current realm is not a world");
        assert!(
            world.waiting.set(waiting).is_ok(),
            "the interfaces are deferred once"
        );
    }
    late_names::defer::<Interfaces>(global);
}

/// The name `name` of the global of the current realm is being defined, so it is not waiting any more.
///
/// A short cut: without it the definition itself asks for the name, which ends the waiting too, by one more look
/// at what was made.
pub(super) fn is_defined(cx: &mut JSContext, name: &str) {
    let host = cx.boa_context().realm().host_defined();
    let waiting = host
        .get::<WorldData>()
        .and_then(|world| world.waiting.get());
    if let Some(waiting) = waiting &&
        let Some(name) = waiting.find(name.as_bytes())
    {
        waiting.ask(name);
    }
}

fn bit(letter: u16) -> u128 {
    if letter < 128 { 1 << letter } else { 0 }
}

/// The longest name that is read from a string that keeps two bytes for each character. All of the tables' are shorter.
const LONGEST: usize = 64;

/// Calls `read` with the bytes of `name`, if it can be a name of a table.
fn with_bytes<R>(name: &JsString, read: impl FnOnce(&[u8]) -> Option<R>) -> Option<R> {
    let text = name.as_str();
    if let Some(bytes) = text.as_latin1() {
        return read(bytes);
    }
    // A piece of a text with other characters is kept as that text is.
    if text.len() > LONGEST {
        return None;
    }
    let mut bytes = [0; LONGEST];
    for (place, unit) in bytes.iter_mut().zip(text.iter()) {
        *place = u8::try_from(unit).ok()?;
    }
    read(&bytes[..text.len()])
}

/// What the world of `global` knows of its interfaces. The realm that is current can be another one.
fn with_waiting<R>(global: &JsObject, read: impl FnOnce(&Waiting) -> Option<R>) -> Option<R> {
    with_own_realm(global, |realm| {
        let host = realm.host_defined();
        read(host.get::<WorldData>()?.waiting.get()?)
    })?
}

fn waiting_name(global: &JsObject, name: &JsString) -> Option<&'static [u8]> {
    let first = name.as_str().get(0)?;
    if FIRST_LETTERS.get() & bit(first) == 0 {
        return None;
    }
    with_bytes(name, |name| {
        with_waiting(global, |waiting| waiting.find(name))
    })
}

/// Runs `body` in the realm of `global`. Nothing that it does runs script.
fn in_realm_of<R>(
    global: &JsObject,
    context: &mut Context,
    body: impl FnOnce(&mut JSContext, HandleObject) -> R,
) -> Option<R> {
    let result = in_native_function(context, |cx| {
        let pointer = object_to_pointer(cx, global);
        // SAFETY: the pointer is only the key of the root below, which is made and dropped here.
        let raw_cx = unsafe { cx.raw_cx_no_gc() };
        crate::rooted!(in(raw_cx) let global = pointer);
        let mut realm = AutoRealm::new_from_handle(cx, global.handle());
        body(&mut realm, global.handle())
    });
    debug_assert!(result.is_ok(), "an interface is made without an exception");
    result.ok()
}

/// The late names of a global object: those of its interfaces.
struct Interfaces;

impl LateNames for Interfaces {
    fn is_waiting(global: &JsObject, name: &JsString) -> bool {
        waiting_name(global, name).is_some()
    }

    fn make(global: &JsObject, name: &JsString, context: &mut Context) {
        if let Some(name) = waiting_name(global, name) {
            in_realm_of(global, context, |cx, handle| {
                define(cx, global, handle, name)
            });
        }
    }

    /// The names of the interfaces that a window has and that are still waiting. One that it does not have stops
    /// waiting, as if it had been asked for.
    ///
    /// The global of a worker gets all its interfaces here: some names of the table are aliases that only a window
    /// has, and the table does not say which.
    fn waiting(global: &JsObject, context: &mut Context) -> Vec<JsString> {
        let Some((interfaces, names)) = with_waiting(global, |waiting| {
            let names = (waiting.interfaces.names)();
            let asked = waiting.asked.borrow();
            let names: Vec<_> = names
                .into_iter()
                .filter(|name| !asked.contains(name))
                .collect();
            Some((waiting.interfaces, names))
        }) else {
            return Vec::new();
        };
        let listed = in_realm_of(global, context, |cx, handle| {
            let is_window = world_exposure(cx) & interfaces.window != 0;
            let mut listed = Vec::with_capacity(names.len());
            for name in names {
                if !is_window {
                    define(cx, global, handle, name);
                } else if (interfaces.enabled)(cx, handle, name) {
                    let text = std::str::from_utf8(name).expect("the names are ASCII");
                    listed.push(JsString::from(text));
                } else {
                    with_waiting(global, |waiting| Some(waiting.ask(name)));
                }
            }
            listed
        });
        listed.unwrap_or_default()
    }
}

/// Makes the prototype object of the interface `proto_id` in the current realm. `false` if the realm has no table to
/// make it from.
///
/// An object of the page has its interface made by the generated `Wrap`, when it is made. In an isolated world it gets
/// its wrapper when the world first sees it, and nothing but the id says what it is.
pub(super) fn make_prototype(context: &mut Context, proto_id: u16) -> bool {
    let interfaces = {
        let host = context.realm().host_defined();
        host.get::<WorldData>()
            .and_then(|world| world.waiting.get())
            .map(|waiting| waiting.interfaces)
    };
    let Some(interfaces) = interfaces else {
        return false;
    };
    let global = context.global_object();
    in_realm_of(&global, context, |cx, handle| {
        (interfaces.make_prototype)(cx, handle, proto_id)
    })
    .is_some()
}

/// Defines the interface `name` of the table, if it is waiting. `cx` is in the realm of `global`.
fn define(cx: &mut JSContext, global: &JsObject, handle: HandleObject, name: &'static [u8]) {
    let interfaces = with_waiting(global, |waiting| {
        waiting.ask(name).then_some(waiting.interfaces)
    });
    if let Some(interfaces) = interfaces {
        (interfaces.define)(cx, handle, name);
    }
}
