// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `js::dom::observable_array`: the object that script sees for an attribute of type `ObservableArray<T>` (issue
//! 20 of `docs/design/boa-swap/milestone-3.md`, `docs/design/boa-swap/observable-arrays.md`).
//!
//! The model is a `Holder` (a reflector and a log of what the steps of the attributes were told) in two
//! interfaces: `Shelf`, whose wrappers are ordinary objects and which has two observable array attributes,
//! `books` and `magazines`, and `Desk`, whose wrappers are proxies (as `Document`'s are), with `papers`. The
//! element type is `DOMString`: the set steps convert a value with `ToString` (a symbol is a `TypeError`), refuse
//! the string `forbidden`, and return the string, so that the list holds what the conversion made; the delete steps
//! refuse the string `stuck`. Every call of a step is written to the holder's log, which is how the tests see the
//! order of the algorithms.
//!
//! The tests are the standard's: the identity of the array, `Array.isArray` and the methods of
//! `Array.prototype`, setting and deleting at an index and the length, `defineProperty`, the keys, `in`, the
//! expando properties, `preventExtensions`, the order of the steps, what a step that throws leaves, assigning the
//! attribute, a second world, and that no wrapper outlives its array. Every test runs on a thread of its own and
//! ends with no wrapper alive, with or without `gc-stress`.
//!
//! Boa only: there is no `js::dom` under the feature `spidermonkey`.

#![cfg(all(feature = "boa", target_pointer_width = "64"))]

use std::cell::RefCell;
use std::ptr::{self, NonNull};
use std::sync::{Mutex, OnceLock, mpsc};

use boa_engine::object::builtins::JsArray;
use boa_engine::object::{FunctionObjectBuilder, JsObject, ObjectInitializer};
use boa_engine::prelude::{Finalize, Trace};
use boa_engine::property::Attribute;
use boa_engine::{
    Context, JsArgs, JsNativeError, JsResult, JsString, JsValue, NativeFunction, Source, js_string,
};
use js::context::JSContext;
use js::dom::observable_array::{ObservableArrayOperations, assign, observable_array};
use js::dom::proxy::{self, ProxyOperations};
use js::dom::{
    Dom, DomObject, DomRoot, DomStruct, PrototypeInitializer, Reflector, install_world,
    set_world_prototype, testing, unwrap_dom, unwrap_dom_value, wrap_object,
};
use js::jsapi::{JSObject, OnNewGlobalHookOption};
use js::realm::AutoRealm;
use js::rust::wrappers2::JS_NewGlobalObject;
use js::rust::{JSEngine, JSEngineHandle, RealmOptions, Runtime, SIMPLE_GLOBAL_CLASS};

// --- The model ---------------------------------------------------------------------------------

const SHELF_ID: u16 = 1;
const DESK_ID: u16 = 2;

/// What both interfaces of the model are: a log of what the steps of the attributes did.
#[repr(C)]
#[derive(Trace, Finalize)]
struct Holder {
    reflector: Reflector,
    #[unsafe_ignore_trace]
    log: RefCell<Vec<String>>,
}

// SAFETY: `#[repr(C)]`, aligned to 8, starts with a `Reflector`, and is only made by `new_holder`, which puts it
// in the collector at once.
unsafe impl DomStruct for Holder {}

// SAFETY: as above; both interfaces of the model are a `Holder`.
unsafe impl DomObject for Holder {
    type ReflectorType = ();

    fn reflector(&self) -> &Reflector {
        &self.reflector
    }

    fn derives(proto_id: u16) -> bool {
        matches!(proto_id, SHELF_ID | DESK_ID)
    }
}

impl PrototypeInitializer for Holder {
    fn set_proto_id(&mut self, id: u16) {
        PrototypeInitializer::set_proto_id(&mut self.reflector, id);
    }
}

fn new_holder(id: u16) -> DomRoot<Holder> {
    let mut value = Holder {
        reflector: Reflector::new(),
        log: RefCell::new(Vec::new()),
    };
    value.set_proto_id(id);
    Dom::new(value).into()
}

// --- The steps of the attributes -----------------------------------------------------------------

fn holder(owner: &JsObject) -> JsResult<DomRoot<Holder>> {
    unwrap_dom::<Holder>(owner).ok_or_else(|| {
        JsNativeError::typ()
            .with_message("the owner is not a Holder")
            .into()
    })
}

/// *Set an indexed value* for an attribute that `label` names: the conversion (`ToString`), the delete steps of the
/// old item, the set steps (which refuse `forbidden`, and read the array's own length for `reentrant`), and the
/// string that the list holds.
fn set_steps(
    label: &str,
    ops: &'static ObservableArrayOperations,
    context: &mut Context,
    owner: &JsObject,
    value: &JsValue,
    index: u32,
    replaced: Option<&JsValue>,
) -> JsResult<JsValue> {
    let converted = value.to_string(context)?;
    let holder = holder(owner)?;
    if let Some(old) = replaced {
        let old = old.to_string(context)?.to_std_string_escaped();
        holder
            .log
            .borrow_mut()
            .push(format!("{label} delete {index} {old}"));
    }
    let text = converted.to_std_string_escaped();
    if text == "forbidden" {
        return Err(JsNativeError::error().with_message("forbidden").into());
    }
    if text == "reentrant" {
        // A step that asks the array about itself, through the proxy, while the array is being changed.
        let array = observable_array(context, owner, ops)?;
        let length = array.get(js_string!("length"), context)?.to_u32(context)?;
        holder
            .log
            .borrow_mut()
            .push(format!("{label} sees length {length}"));
    }
    holder
        .log
        .borrow_mut()
        .push(format!("{label} set {index} {text}"));
    Ok(converted.into())
}

fn delete_steps(
    label: &str,
    context: &mut Context,
    owner: &JsObject,
    value: &JsValue,
    index: u32,
) -> JsResult<()> {
    let text = value.to_string(context)?.to_std_string_escaped();
    if text == "stuck" {
        return Err(JsNativeError::error().with_message("stuck").into());
    }
    holder(owner)?
        .log
        .borrow_mut()
        .push(format!("{label} delete {index} {text}"));
    Ok(())
}

/// One attribute of the model: its two functions, as the generator writes them, and its table.
macro_rules! attribute {
    ($module:ident, $label:literal, $prototype_id:expr, $index:expr) => {
        mod $module {
            use super::*;

            fn on_set(
                context: &mut Context,
                owner: &JsObject,
                value: &JsValue,
                index: u32,
                replaced: Option<&JsValue>,
            ) -> JsResult<JsValue> {
                set_steps($label, &OPS, context, owner, value, index, replaced)
            }

            fn on_delete(
                context: &mut Context,
                owner: &JsObject,
                value: &JsValue,
                index: u32,
            ) -> JsResult<()> {
                delete_steps($label, context, owner, value, index)
            }

            pub(super) static OPS: ObservableArrayOperations = ObservableArrayOperations {
                prototype_id: $prototype_id,
                index: $index,
                on_set,
                on_delete,
            };

            /// The getter: the array of the object that `this` is.
            pub(super) fn get(
                this: &JsValue,
                _: &[JsValue],
                context: &mut Context,
            ) -> JsResult<JsValue> {
                let Some(owner) = this
                    .as_object()
                    .filter(|_| unwrap_dom_value::<Holder>(this).is_some())
                else {
                    return Err(JsNativeError::typ().with_message("not a Holder").into());
                };
                Ok(observable_array(context, &owner, &OPS)?.into())
            }

            /// The setter: the sequence that script assigned, read as a list of values, goes to `assign`.
            pub(super) fn set(
                this: &JsValue,
                args: &[JsValue],
                context: &mut Context,
            ) -> JsResult<JsValue> {
                let Some(owner) = this
                    .as_object()
                    .filter(|_| unwrap_dom_value::<Holder>(this).is_some())
                else {
                    return Err(JsNativeError::typ().with_message("not a Holder").into());
                };
                let sequence = args.get_or_undefined(0).to_object(context)?;
                let length = sequence
                    .get(js_string!("length"), context)?
                    .to_u32(context)?;
                let mut values = Vec::new();
                for index in 0..length {
                    values.push(sequence.get(index, context)?);
                }
                assign(context, &owner, &OPS, &values)?;
                Ok(JsValue::undefined())
            }
        }
    };
}

attribute!(books, "books", SHELF_ID, 0);
attribute!(magazines, "magazines", SHELF_ID, 1);
attribute!(papers, "papers", DESK_ID, 0);

// --- `Desk` is a proxy, as `Document` is --------------------------------------------------------------

const NO_PROPERTIES: ProxyOperations = ProxyOperations {
    indexed_getter: None,
    indexed_setter: None,
    named_getter: None,
    named_setter: None,
    named_deleter: None,
    length: None,
    supported_names: None,
    unenumerable_named_properties: false,
    override_builtins: false,
};

// --- The natives of the world --------------------------------------------------------------------

fn make(id: u16, context: &mut Context) -> JsResult<JsValue> {
    let object = new_holder(id);
    Ok(wrap_object(&*object, context).into())
}

fn make_shelf(_: &JsValue, _: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    make(SHELF_ID, context)
}

fn make_desk(_: &JsValue, _: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    make(DESK_ID, context)
}

/// `logOf(holder)`: what the steps of the holder's attributes were told, as an array of strings.
fn log_of(_: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let Some(holder) = unwrap_dom_value::<Holder>(args.get_or_undefined(0)) else {
        return Err(JsNativeError::typ().with_message("not a Holder").into());
    };
    let entries: Vec<JsValue> = holder
        .log
        .borrow()
        .iter()
        .map(|line| JsString::from(line.as_str()).into())
        .collect();
    Ok(JsArray::from_iter(entries, context).into())
}

fn clear_log(_: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let Some(holder) = unwrap_dom_value::<Holder>(args.get_or_undefined(0)) else {
        return Err(JsNativeError::typ().with_message("not a Holder").into());
    };
    holder.log.borrow_mut().clear();
    Ok(JsValue::undefined())
}

/// Makes the current realm a world with the two interfaces: a prototype object for each with the accessors of its
/// attributes, the handler of `Desk`'s proxies, and the functions that make objects.
fn set_up_world(context: &mut Context, number: u32) -> JsResult<()> {
    install_world(context, number);
    type Native = fn(&JsValue, &[JsValue], &mut Context) -> JsResult<JsValue>;
    let function = |context: &mut Context, native: Native| {
        FunctionObjectBuilder::new(context.realm(), NativeFunction::from_fn_ptr(native)).build()
    };
    let (books_get, books_set) = (function(context, books::get), function(context, books::set));
    let (magazines_get, magazines_set) = (
        function(context, magazines::get),
        function(context, magazines::set),
    );
    let (papers_get, papers_set) = (
        function(context, papers::get),
        function(context, papers::set),
    );
    let shelf = ObjectInitializer::new(context)
        .accessor(
            js_string!("books"),
            Some(books_get),
            Some(books_set),
            Attribute::CONFIGURABLE,
        )
        .accessor(
            js_string!("magazines"),
            Some(magazines_get),
            Some(magazines_set),
            Attribute::CONFIGURABLE,
        )
        .build();
    set_world_prototype(context, SHELF_ID, &shelf);
    context.register_global_property(js_string!("ShelfPrototype"), shelf, Attribute::all())?;
    let desk_prototype = ObjectInitializer::new(context)
        .accessor(
            js_string!("papers"),
            Some(papers_get),
            Some(papers_set),
            Attribute::CONFIGURABLE,
        )
        .build();
    set_world_prototype(context, DESK_ID, &desk_prototype);
    context.register_global_property(
        js_string!("DeskPrototype"),
        desk_prototype,
        Attribute::all(),
    )?;
    proxy::create_proxy_handler(context, DESK_ID, &NO_PROPERTIES);
    for (name, native) in [
        ("makeShelf", make_shelf as Native),
        ("makeDesk", make_desk),
        ("logOf", log_of),
        ("clearLog", clear_log),
    ] {
        context.register_global_builtin_callable(
            JsString::from(name),
            0,
            NativeFunction::from_fn_ptr(native),
        )?;
    }
    Ok(())
}

// --- The harness -----------------------------------------------------------------------------------

fn engine_handle() -> JSEngineHandle {
    static HANDLE: OnceLock<Mutex<JSEngineHandle>> = OnceLock::new();
    HANDLE
        .get_or_init(|| {
            let (sender, receiver) = mpsc::channel();
            std::thread::spawn(move || {
                let engine = JSEngine::init().expect("the engine starts once in a process");
                sender.send(engine.handle()).expect("the test is waiting");
                loop {
                    std::thread::park();
                }
            });
            Mutex::new(receiver.recv().expect("the engine thread sends a handle"))
        })
        .lock()
        .expect("the handle is not poisoned")
        .clone()
}

/// The worlds of a test, each a realm with a global that a `Heap` holds.
struct Worlds {
    // Boxed so that a `Heap` stays where it is while handles to it are in use.
    #[expect(clippy::vec_box)]
    globals: Vec<Box<js::jsapi::Heap<*mut JSObject>>>,
}

impl Worlds {
    fn new(cx: &mut JSContext, count: u32) -> Worlds {
        let options = RealmOptions::default();
        let mut worlds = Worlds {
            globals: Vec::new(),
        };
        for number in 0..count {
            // SAFETY: the global is held by a `Heap` before anything else can allocate.
            let global = unsafe {
                JS_NewGlobalObject(
                    cx,
                    &SIMPLE_GLOBAL_CLASS,
                    ptr::null_mut(),
                    OnNewGlobalHookOption::FireOnNewGlobalHook,
                    &*options,
                )
            };
            assert!(!global.is_null());
            worlds.globals.push(js::jsapi::Heap::boxed(global));
            worlds.run(cx, number as usize, |context| {
                set_up_world(context, number).expect("a world can be set up");
            });
        }
        worlds
    }

    fn run<R>(&self, cx: &mut JSContext, world: usize, f: impl FnOnce(&mut Context) -> R) -> R {
        let target = NonNull::new(self.globals[world].get()).expect("a global");
        let mut realm = AutoRealm::new(cx, target);
        f(js::interop::context(&mut realm))
    }

    /// Evaluates `code` in a world and returns what it gives, which must be a boolean.
    #[track_caller]
    fn check(&self, cx: &mut JSContext, world: usize, code: &str) -> bool {
        self.run(cx, world, |context| {
            // In a block, so that two checks of one page can each declare `const l` (a script's `const` is
            // global for the realm, and a second declaration of the name is a `SyntaxError`).
            let block = format!("{{ {code}\n}}");
            match context.eval(Source::from_bytes(block.as_str())) {
                Ok(value) => value
                    .as_boolean()
                    .unwrap_or_else(|| panic!("not a boolean: {code}")),
                Err(error) => panic!("script failed in world {world}: {error}\n{code}"),
            }
        })
    }

    /// Evaluates `code` in the page world and drops what it gives.
    #[track_caller]
    fn eval(&self, cx: &mut JSContext, code: &str) {
        self.run(cx, 0, |context| {
            if let Err(error) = context.eval(Source::from_bytes(code)) {
                panic!("script failed: {error}\n{code}");
            }
        });
    }
}

/// Runs `test` on a thread of its own, with a runtime and one page world, and then shuts the thread down and
/// checks that no wrapper is left alive once the runtime has gone.
#[track_caller]
fn in_a_page(test: impl FnOnce(&Worlds, &mut JSContext) + Send + 'static) {
    let report = testing::on_a_thread_of_its_own(move || {
        let mut runtime = Runtime::new(engine_handle());
        let worlds = Worlds::new(runtime.cx(), 1);
        test(&worlds, runtime.cx());
        drop(worlds);
        drop(runtime);
    });
    assert_eq!(
        report.live_wrappers,
        Some(0),
        "the test leaves a wrapper alive"
    );
}

#[track_caller]
fn all_true(checks: &[&str]) {
    let checks: Vec<String> = checks.iter().map(|c| (*c).to_owned()).collect();
    in_a_page(move |worlds, cx| {
        for check in &checks {
            assert!(worlds.check(cx, 0, check), "false: {check}");
        }
    });
}

// --- The array ---------------------------------------------------------------------------------------

#[test]
fn the_array_is_the_same_object_each_time_and_is_not_a_property_of_its_owner() {
    all_true(&[
        "const s = makeShelf(); s.books === s.books && s.magazines === s.magazines && s.books !== s.magazines",
        "const a = makeShelf(), b = makeShelf(); a.books !== b.books && a.magazines !== b.magazines",
        "const d = makeDesk(); d.papers === d.papers && d.papers !== makeDesk().papers",
        "const s = makeShelf(); const a = s.books; s.x = 1; delete s.x; a === s.books",
        // The array is the attribute's, which the prototype has as an accessor; the owner has no property for it.
        "const s = makeShelf(); s.books; Reflect.ownKeys(s).length === 0 && !s.hasOwnProperty('books')",
        "const d = makeDesk(); d.papers; Reflect.ownKeys(d).length === 0",
        "typeof Object.getOwnPropertyDescriptor(ShelfPrototype, 'books').get === 'function'",
        // Called on something that is not a `Holder`, the getter is a `TypeError`.
        "try { Object.getOwnPropertyDescriptor(ShelfPrototype, 'books').get.call({}); false } catch (e) { e instanceof TypeError }",
    ]);
}

#[test]
fn it_is_an_array_and_has_the_methods_of_arrays() {
    all_true(&[
        "Array.isArray(makeShelf().books) && Array.isArray(makeDesk().papers)",
        "const a = makeShelf().books; Object.getPrototypeOf(a) === Array.prototype && a instanceof Array && a.length === 0",
        "const a = makeShelf().books; a.push('x', 'y', 'z') === 3 && a.join() === 'x,y,z' && a.map(s => s.toUpperCase()).join() === 'X,Y,Z' \
         && [...a].length === 3 && Array.from(a).length === 3 && a.includes('y') && a.indexOf('z') === 2",
        "const a = makeShelf().books; a.push('b', 'a', 'c'); a.sort(); const sorted = a.join(); a.reverse(); sorted === 'a,b,c' && a.join() === 'c,b,a'",
        "const a = makeShelf().books; a.push('a', 'b', 'c'); a.pop() === 'c' && a.length === 2 && a.shift() === 'a' && a.join() === 'b'",
        "const a = makeShelf().books; a.push('a', 'b', 'c'); a.splice(1, 1)[0] === 'b' && a.join() === 'a,c' && a.unshift('z') === 3 && a.join() === 'z,a,c'",
        "const a = makeShelf().books; a.push('1', '2'); JSON.stringify(a) === '[\"1\",\"2\"]' && String(a) === '1,2' && Object.prototype.toString.call(a) === '[object Array]'",
        "const a = makeShelf().books; a.push('a', 'b'); let seen = ''; for (const x of a) seen += x; for (const i in a) seen += i; seen === 'ab01'",
        "const a = makeShelf().books; a.push('a', 'b'); a.concat(['c']).join() === 'a,b,c' && [].concat(a).length === 2",
        "const a = makeShelf().books; a.push('a', 'b', 'c'); a.fill('q', 1); a.join() === 'a,q,q'",
        "const a = makeShelf().books; a.push('a', 'b'); a.forEach((v, i) => { if (a[i] !== v) throw 1; }); a.every(s => typeof s === 'string')",
    ]);
}

#[test]
fn the_set_steps_run_in_order_and_a_replacement_deletes_the_old_item_first() {
    all_true(&[
        "const s = makeShelf(); s.books.push('a', 'b'); JSON.stringify(logOf(s)) === '[\"books set 0 a\",\"books set 1 b\"]'",
        "const s = makeShelf(); s.books.push('a'); clearLog(s); s.books[0] = 'z'; \
         JSON.stringify(logOf(s)) === '[\"books delete 0 a\",\"books set 0 z\"]' && s.books[0] === 'z'",
        // Each attribute has its own steps.
        "const s = makeShelf(); s.books.push('a'); s.magazines.push('m'); \
         JSON.stringify(logOf(s)) === '[\"books set 0 a\",\"magazines set 0 m\"]'",
        // The owner of an array of a proxy is the proxy, which the steps unwrap.
        "const d = makeDesk(); d.papers.push('p'); JSON.stringify(logOf(d)) === '[\"papers set 0 p\"]'",
        // A step that looks at the array while it is being changed sees the list as it was.
        "const s = makeShelf(); const a = s.books; a.push('a'); clearLog(s); a.push('reentrant'); \
         JSON.stringify(logOf(s)) === '[\"books sees length 1\",\"books set 1 reentrant\"]' && a.length === 2",
    ]);
}

#[test]
fn the_list_holds_what_the_conversion_made_and_a_value_that_does_not_convert_changes_nothing() {
    all_true(&[
        "const a = makeShelf().books; a[0] = 5; a[0] === '5' && typeof a[0] === 'string'",
        // A replacement keeps what the conversion made as well, and the old item goes first.
        "const a = makeShelf().books; a.push('x'); a[0] = 7; a[0] === '7' && typeof a[0] === 'string' && a.length === 1",
        "const a = makeShelf().books; a.push(1, null, undefined); a.join() === '1,null,undefined'",
        "const s = makeShelf(); const a = s.books; try { a.push(Symbol()); false } catch (e) { e instanceof TypeError && a.length === 0 && logOf(s).length === 0 }",
        // The conversion comes before the delete steps of the item that goes.
        "const s = makeShelf(); const a = s.books; a.push('a'); clearLog(s); \
         try { a[0] = Symbol(); false } catch (e) { e instanceof TypeError && a[0] === 'a' && logOf(s).length === 0 }",
        // The set steps come after them, so a throw there leaves the old item in the list and its steps done.
        "const s = makeShelf(); const a = s.books; a.push('a'); clearLog(s); \
         try { a[0] = 'forbidden'; false } catch (e) { e.message === 'forbidden' && a[0] === 'a' && JSON.stringify(logOf(s)) === '[\"books delete 0 a\"]' }",
        "const a = makeShelf().books; try { a.push('forbidden'); false } catch (e) { a.length === 0 }",
    ]);
}

#[test]
fn setting_the_length_runs_the_delete_steps_last_item_first_and_refuses_what_would_grow_the_array()
{
    all_true(&[
        "const s = makeShelf(); const a = s.books; a.push('a', 'b', 'c'); clearLog(s); a.length = 1; \
         a.length === 1 && JSON.stringify(logOf(s)) === '[\"books delete 2 c\",\"books delete 1 b\"]'",
        "const a = makeShelf().books; a.push('a', 'b'); a.length = 0; a.length === 0 && a[0] === undefined && !(0 in a)",
        "const a = makeShelf().books; a.push('a', 'b'); a.length = '1'; a.length === 1",
        "const a = makeShelf().books; a.push('a'); a.length = 5; a.length === 1",
        "const a = makeShelf().books; a.push('a'); try { (function () { 'use strict'; a.length = 5; })(); false } catch (e) { e instanceof TypeError }",
        "const a = makeShelf().books; a.push('a'); Reflect.set(a, 'length', 5) === false && Reflect.set(a, 'length', 1) === true",
        // A length that is not a `ToUint32` of itself is a `RangeError`.
        "const a = makeShelf().books; a.push('a'); [-1, 1.5, 'x', NaN, 2 ** 32].every(n => { try { a.length = n; return false } catch (e) { return e instanceof RangeError } })",
        // A step that throws stops the shortening where it is.
        "const s = makeShelf(); const a = s.books; a.push('a', 'stuck', 'c'); \
         try { a.length = 0; false } catch (e) { e.message === 'stuck' && a.length === 2 && a[1] === 'stuck' }",
    ]);
}

#[test]
fn an_item_is_set_at_an_index_up_to_the_end_and_deleted_only_from_the_end() {
    all_true(&[
        "const a = makeShelf().books; a[0] = 'x'; a[1] = 'y'; a.length === 2 && a[0] === 'x' && a[1] === 'y'",
        "const a = makeShelf().books; a['0'] = 'x'; a[0] === 'x'",
        // Past the end the assignment is refused: ignored in sloppy code, a `TypeError` in strict code.
        "const a = makeShelf().books; a[3] = 'x'; a.length === 0 && a[3] === undefined && !(3 in a)",
        "const a = makeShelf().books; try { (function () { 'use strict'; a[3] = 'x'; })(); false } catch (e) { e instanceof TypeError }",
        "const a = makeShelf().books; a.push('a', 'b', 'c'); delete a[2] && a.length === 2 && a.join() === 'a,b'",
        "const a = makeShelf().books; a.push('a', 'b'); !Reflect.deleteProperty(a, 0) && a.length === 2 && !Reflect.deleteProperty(a, 5) \
         && !Reflect.deleteProperty(a, 'length') && Reflect.deleteProperty(a, 1) && a.length === 1",
        "const a = makeShelf().books; try { (function () { 'use strict'; delete a[0]; })(); false } catch (e) { e instanceof TypeError }",
        "const s = makeShelf(); const a = s.books; a.push('a', 'stuck'); try { a.pop(); false } catch (e) { e.message === 'stuck' && a.length === 2 }",
    ]);
}

#[test]
fn define_property_takes_a_data_descriptor_that_leaves_the_array_as_it_is() {
    all_true(&[
        "const a = makeShelf().books; Object.defineProperty(a, 0, { value: 'v' }); a[0] === 'v' && a.length === 1",
        "const a = makeShelf().books; Object.defineProperty(a, 0, { value: 'v', writable: true, enumerable: true, configurable: true }); a[0] === 'v'",
        "const a = makeShelf().books; a.push('a'); Object.defineProperty(a, 0, { value: 'w' }); a[0] === 'w'",
        "const a = makeShelf().books; Reflect.defineProperty(a, 0, {}) === true && a.length === 0",
        // An accessor, or a property that is not configurable, not enumerable or not writable, is refused.
        "const a = makeShelf().books; [{ get() { return 1; } }, { value: 'v', configurable: false }, { value: 'v', enumerable: false }, \
         { value: 'v', writable: false }].every(d => Reflect.defineProperty(a, 0, d) === false) && a.length === 0",
        "const a = makeShelf().books; try { Object.defineProperty(a, 0, { get() { return 1; } }); false } catch (e) { e instanceof TypeError }",
        // `length`: not an accessor, not configurable, not enumerable, writable; a value is the new length.
        "const a = makeShelf().books; a.push('a', 'b'); [{ get() { return 1; } }, { value: 0, configurable: true }, { value: 0, enumerable: true }, \
         { value: 0, writable: false }].every(d => Reflect.defineProperty(a, 'length', d) === false) && a.length === 2",
        "const a = makeShelf().books; a.push('a', 'b'); Object.defineProperty(a, 'length', { value: 1 }); a.length === 1",
        "const a = makeShelf().books; a.push('a'); Reflect.defineProperty(a, 'length', {}) === true && Reflect.defineProperty(a, 'length', { writable: true }) === true && a.length === 1",
        // Anything else is defined on the array's target.
        "const a = makeShelf().books; Object.defineProperty(a, 'foo', { value: 1, configurable: true }); a.foo === 1 && a.hasOwnProperty('foo')",
    ]);
}

#[test]
fn the_own_properties_are_the_standards() {
    all_true(&[
        "const a = makeShelf().books; a.push('x'); const d = Object.getOwnPropertyDescriptor(a, 0); \
         d.value === 'x' && d.writable && d.enumerable && d.configurable",
        "const d = Object.getOwnPropertyDescriptor(makeShelf().books, 'length'); d.value === 0 && d.writable && !d.enumerable && !d.configurable",
        "const a = makeShelf().books; a.push('a', 'b'); Object.getOwnPropertyDescriptor(a, 'length').value === 2",
        "Object.getOwnPropertyDescriptor(makeShelf().books, 3) === undefined && Object.getOwnPropertyDescriptor(makeShelf().books, 'push') === undefined",
        "const a = makeShelf().books; a.push('a', 'b'); 0 in a && 1 in a && !(2 in a) && 'length' in a && 'push' in a && !(-1 in a)",
        "const a = makeShelf().books; a.push('a'); a.hasOwnProperty(0) && a.hasOwnProperty('length') && !a.hasOwnProperty(1) && !a.hasOwnProperty('push')",
        "const a = makeShelf().books; a.push('a', 'b', 'c'); JSON.stringify(Reflect.ownKeys(a)) === '[\"0\",\"1\",\"2\",\"length\"]'",
        "const a = makeShelf().books; a.push('a', 'b'); JSON.stringify(Object.keys(a)) === '[\"0\",\"1\"]' \
         && JSON.stringify(Object.entries(a)) === '[[\"0\",\"a\"],[\"1\",\"b\"]]'",
        "const a = makeShelf().books; a.push('a'); a.foo = 1; a[Symbol.for('s')] = 2; \
         JSON.stringify(Reflect.ownKeys(a).map(String)) === '[\"0\",\"length\",\"foo\",\"Symbol(s)\"]'",
    ]);
}

#[test]
fn what_script_puts_on_an_array_stays_on_it() {
    all_true(&[
        "const a = makeShelf().books; a.foo = 1; a.foo === 1 && a.hasOwnProperty('foo') && delete a.foo && a.foo === undefined",
        "const a = makeShelf().books; a.tag = 't'; a.push('x'); a.pop(); a.tag === 't'",
        "const a = makeShelf().books; a.push('x'); a.foo = 1; Object.keys(a).join() === '0,foo'",
        "const a = makeShelf().books; Array.prototype.shout = function () { return this.length; }; a.push('x'); const r = a.shout() === 1; delete Array.prototype.shout; r",
        // A setter further up the chain sees the array as its receiver.
        "const a = makeShelf().books; let seen; Object.defineProperty(Array.prototype, 'spy', { set(v) { seen = this; }, configurable: true }); \
         a.spy = 1; delete Array.prototype.spy; seen === a",
    ]);
}

#[test]
fn an_array_cannot_be_made_not_extensible() {
    all_true(&[
        "const a = makeShelf().books; try { Object.preventExtensions(a); false } catch (e) { e instanceof TypeError }",
        "const a = makeShelf().books; try { Object.seal(a); false } catch (e) { e instanceof TypeError }",
        "const a = makeShelf().books; try { Object.freeze(a); false } catch (e) { e instanceof TypeError }",
        "const a = makeShelf().books; Reflect.preventExtensions(a) === false && Object.isExtensible(a)",
    ]);
}

#[test]
fn a_function_that_script_puts_on_object_prototype_is_not_a_trap() {
    // The handler has no prototype but the object that holds the traps, which has none: `Object.prototype` is not
    // asked for the traps that the handler does not have (`isExtensible`, `getPrototypeOf`, ...).
    all_true(&[
        "for (const name of ['getPrototypeOf', 'setPrototypeOf', 'isExtensible', 'apply', 'construct', 'get', 'set', 'has', 'ownKeys']) \
           Object.prototype[name] = function () { throw new Error('a trap: ' + name); }; \
         const a = makeShelf().books; a.push('a'); \
         Object.isExtensible(a) && Object.getPrototypeOf(a) === Array.prototype && a.length === 1 && a[0] === 'a' && Array.isArray(a) && 0 in a \
         && Reflect.ownKeys(a).length === 2",
    ]);
}

// --- Assigning the attribute -----------------------------------------------------------------------

#[test]
fn assigning_the_attribute_empties_the_array_and_sets_each_value_in_the_same_array() {
    all_true(&[
        "const s = makeShelf(); const a = s.books; a.push('x', 'y'); clearLog(s); s.books = ['p', 'q', 'r']; \
         s.books === a && a.join() === 'p,q,r' \
         && JSON.stringify(logOf(s)) === '[\"books delete 1 y\",\"books delete 0 x\",\"books set 0 p\",\"books set 1 q\",\"books set 2 r\"]'",
        "const s = makeShelf(); s.books.push('x'); s.books = []; s.books.length === 0",
        "const s = makeShelf(); s.books = { length: 2, 0: 'a', 1: 'b' }; s.books.join() === 'a,b'",
        "const d = makeDesk(); d.papers = ['a', 'b']; d.papers.join() === 'a,b' && Array.isArray(d.papers)",
        // A value that does not convert stops the assignment where it is: what was done stays.
        "const s = makeShelf(); try { s.books = ['a', Symbol(), 'c']; false } catch (e) { e instanceof TypeError && s.books.join() === 'a' }",
        "const s = makeShelf(); try { s.books = ['a', 'forbidden']; false } catch (e) { s.books.join() === 'a' }",
        // The other attribute is not touched.
        "const s = makeShelf(); s.magazines.push('m'); s.books = ['b']; s.magazines.join() === 'm'",
        "try { Object.getOwnPropertyDescriptor(ShelfPrototype, 'books').set.call({}, []); false } catch (e) { e instanceof TypeError }",
    ]);
}

// --- Worlds and collection --------------------------------------------------------------------------

#[test]
fn a_second_world_has_arrays_and_traps_of_its_own() {
    let report = testing::on_a_thread_of_its_own(move || {
        let mut runtime = Runtime::new(engine_handle());
        let worlds = Worlds::new(runtime.cx(), 2);
        let cx = runtime.cx();
        for (world, code) in [
            (
                0,
                "globalThis.s = makeShelf(); s.books.push('a'); s.books.length === 1",
            ),
            (
                1,
                "globalThis.s = makeShelf(); s.books.push('b', 'c'); s.books.length === 2",
            ),
            (0, "s.books.length === 1 && s.books.join() === 'a'"),
            (1, "s.books.length === 2 && s.books.join() === 'b,c'"),
            // Each array has the prototype of its own world.
            (
                1,
                "Object.getPrototypeOf(s.books) === Array.prototype && Array.isArray(s.books)",
            ),
            (
                1,
                "globalThis.d = makeDesk(); d.papers.push('p'); d.papers.join() === 'p' && JSON.stringify(logOf(d)) === '[\"papers set 0 p\"]'",
            ),
        ] {
            assert!(
                worlds.check(cx, world, code),
                "false in world {world}: {code}"
            );
        }
        drop(worlds);
        drop(runtime);
    });
    assert_eq!(
        report.live_wrappers,
        Some(0),
        "the test leaves a wrapper alive"
    );
}

#[test]
fn an_array_keeps_its_items_and_its_owner_through_collections() {
    in_a_page(|worlds, cx| {
        worlds.eval(
            cx,
            "globalThis.s = makeShelf(); s.books.push('a', 'b'); globalThis.a = s.books; a.tag = 't'; \
             globalThis.d = makeDesk(); d.papers.push('p'); globalThis.p = d.papers;",
        );
        for _ in 0..3 {
            boa_engine::gc::force_collect();
        }
        for check in [
            "a === s.books && a.length === 2 && a.tag === 't' && a.join() === 'a,b'",
            "p === d.papers && p.join() === 'p'",
            "s.books.push('c'); a.join() === 'a,b,c' && JSON.stringify(logOf(s)) === '[\"books set 0 a\",\"books set 1 b\",\"books set 2 c\"]'",
        ] {
            assert!(worlds.check(cx, 0, check), "false: {check}");
        }
        // An array that script holds keeps its owner alive: the two wrappers (the shelf's and the desk's) stay.
        worlds.eval(cx, "globalThis.s = null; globalThis.d = null;");
        boa_engine::gc::force_collect();
        assert_eq!(
            js::dom::live_wrappers().expect("a debug build counts wrappers"),
            2
        );
        assert!(worlds.check(cx, 0, "a.push('d'); a.length === 4 && p.length === 1"));
        worlds.eval(cx, "globalThis.a = null; globalThis.p = null;");
        for _ in 0..3 {
            boa_engine::gc::force_collect();
        }
        assert_eq!(
            js::dom::live_wrappers().expect("a debug build counts wrappers"),
            0,
            "a wrapper outlives its array"
        );
    });
}

#[test]
fn an_array_that_script_dropped_goes_with_its_owner() {
    in_a_page(|worlds, cx| {
        for _ in 0..50 {
            worlds.eval(
                cx,
                "{ const s = makeShelf(); s.books.push('a', 'b'); s.magazines.push('m'); makeDesk().papers.push('p'); s.books.x = 1; }",
            );
        }
        boa_engine::gc::force_collect();
        assert_eq!(
            js::dom::live_wrappers().expect("a debug build counts wrappers"),
            0,
            "a wrapper outlives its array"
        );
    });
}
