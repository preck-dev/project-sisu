// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `js::dom::proxy`: the proxy that script sees for an object of an interface with indexed or named
//! properties (issue 20 of `docs/design/boa-swap/milestone-3.md`, `docs/design/boa-swap/proxies.md`).
//!
//! The model is a `Collection` (a reflector, a list of strings and a list of names with values) in four
//! interfaces that differ in what they declare, each with a prototype object that has a method and a getter of
//! its own, and each with a table of its operations, [`ProxyOperations`], as the binding generator writes it:
//!
//! | interface | declares |
//! | --- | --- |
//! | `List` | an indexed getter and setter, `length` |
//! | `Names` | a named getter, setter and deleter, the supported names |
//! | `Both` | an indexed getter, a named getter, `[LegacyUnenumerableNamedProperties]`, no setters |
//! | `Override` | a named getter, `[LegacyOverrideBuiltIns]` |
//!
//! The tests are the standard's own for a legacy platform object: reading, the key order, `in`, own
//! properties, setting, deleting, defining, the expando properties, the prototype chain, the realm that the
//! operations run in, and that a method called on the object finds the DOM object. Every test runs on a thread of
//! its own and ends with no wrapper alive, with or without `gc-stress`.
//!
//! Boa only: there is no `js::dom` under the feature `spidermonkey`.

#![cfg(all(feature = "boa", target_pointer_width = "64"))]

use std::cell::{Cell, RefCell};
use std::ptr::{self, NonNull};
use std::sync::{Mutex, OnceLock, mpsc};

use boa_engine::object::{FunctionObjectBuilder, JsObject, ObjectInitializer};
use boa_engine::prelude::{Finalize, Trace};
use boa_engine::property::{Attribute, PropertyDescriptor};
use boa_engine::{
    Context, JsArgs, JsNativeError, JsResult, JsString, JsValue, NativeFunction, Source, js_string,
};
use js::context::JSContext;
use js::dom::interface::{
    Attributes, Function, InterfaceSpec, Member, PrototypeBase, create_interface,
};
use js::dom::proxy::{self, ProxyOperations};
use js::dom::{
    Dom, DomObject, DomRoot, DomStruct, PrototypeInitializer, Reflector, install_world,
    set_world_prototype, testing, unwrap_dom, unwrap_dom_value, wrap, wrap_object, wrapper_realm,
    wrapper_world,
};
use js::jsapi::{ESClass, JSObject, OnNewGlobalHookOption};
use js::realm::AutoRealm;
use js::rooted;
use js::rust::wrappers2::{GetBuiltinClass, JS_NewGlobalObject};
use js::rust::{JSEngine, JSEngineHandle, RealmOptions, Runtime, SIMPLE_GLOBAL_CLASS};

// --- The model ---------------------------------------------------------------------------------

const LIST_ID: u16 = 1;
const NAMES_ID: u16 = 2;
const BOTH_ID: u16 = 3;
const OVERRIDE_ID: u16 = 4;

/// What every interface of the model is: a list of strings and a list of names with values.
#[repr(C)]
#[derive(Trace, Finalize)]
struct Collection {
    reflector: Reflector,
    #[unsafe_ignore_trace]
    items: RefCell<Vec<String>>,
    #[unsafe_ignore_trace]
    named: RefCell<Vec<(String, String)>>,
}

// SAFETY: `#[repr(C)]`, aligned to 8, starts with a `Reflector`, and is only made by `new_collection`, which puts
// it in the collector at once.
unsafe impl DomStruct for Collection {}

// SAFETY: as above; every interface of the model is a `Collection`.
unsafe impl DomObject for Collection {
    type ReflectorType = ();

    fn reflector(&self) -> &Reflector {
        &self.reflector
    }

    fn derives(proto_id: u16) -> bool {
        matches!(proto_id, LIST_ID | NAMES_ID | BOTH_ID | OVERRIDE_ID)
    }
}

impl PrototypeInitializer for Collection {
    fn set_proto_id(&mut self, id: u16) {
        PrototypeInitializer::set_proto_id(&mut self.reflector, id);
    }
}

/// A collection that is in the collector and has the prototype id `id`.
fn new_collection(id: u16, items: &[&str], named: &[(&str, &str)]) -> DomRoot<Collection> {
    let mut value = Collection {
        reflector: Reflector::new(),
        items: RefCell::new(items.iter().map(|s| (*s).to_owned()).collect()),
        named: RefCell::new(
            named
                .iter()
                .map(|(n, v)| ((*n).to_owned(), (*v).to_owned()))
                .collect(),
        ),
    };
    value.set_proto_id(id);
    // `from_box` would set the prototype id of the type; the model's ids are chosen here instead.
    Dom::new(value).into()
}

// --- The operations ------------------------------------------------------------------------------

fn collection(target: &JsObject) -> JsResult<DomRoot<Collection>> {
    unwrap_dom::<Collection>(target)
        .ok_or_else(|| JsNativeError::typ().with_message("not a collection").into())
}

fn string(value: &str) -> JsValue {
    JsString::from(value).into()
}

/// The item at `index`. An item `the realm` stands for the global object of the realm that is current here, which is
/// where a wrapper would be made, and an item `an error` for an exception.
fn indexed_getter(
    context: &mut Context,
    target: &JsObject,
    index: u32,
) -> JsResult<Option<JsValue>> {
    let collection = collection(target)?;
    let items = collection.items.borrow();
    match items.get(index as usize).map(String::as_str) {
        Some("the realm") => Ok(Some(context.global_object().into())),
        Some("an error") => Err(JsNativeError::typ().with_message("an error").into()),
        item => Ok(item.map(string)),
    }
}

fn indexed_setter(
    context: &mut Context,
    target: &JsObject,
    index: u32,
    value: &JsValue,
) -> JsResult<()> {
    let text = value.to_string(context)?.to_std_string_escaped();
    let collection = collection(target)?;
    let mut items = collection.items.borrow_mut();
    if index as usize >= items.len() {
        items.resize(index as usize + 1, String::new());
    }
    items[index as usize] = text;
    Ok(())
}

fn length(_: &mut Context, target: &JsObject) -> JsResult<u32> {
    Ok(collection(target)?.items.borrow().len() as u32)
}

fn named_getter(_: &mut Context, target: &JsObject, name: &JsString) -> JsResult<Option<JsValue>> {
    let name = name.to_std_string_escaped();
    Ok(collection(target)?
        .named
        .borrow()
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, value)| string(value)))
}

fn named_setter(
    context: &mut Context,
    target: &JsObject,
    name: &JsString,
    value: &JsValue,
) -> JsResult<()> {
    let name = name.to_std_string_escaped();
    let text = value.to_string(context)?.to_std_string_escaped();
    let collection = collection(target)?;
    let mut named = collection.named.borrow_mut();
    match named.iter_mut().find(|(n, _)| *n == name) {
        Some(row) => row.1 = text,
        None => named.push((name, text)),
    }
    Ok(())
}

fn named_deleter(_: &mut Context, target: &JsObject, name: &JsString) -> JsResult<()> {
    let name = name.to_std_string_escaped();
    collection(target)?
        .named
        .borrow_mut()
        .retain(|(n, _)| *n != name);
    Ok(())
}

fn supported_names(_: &mut Context, target: &JsObject) -> JsResult<Vec<JsString>> {
    Ok(collection(target)?
        .named
        .borrow()
        .iter()
        .map(|(n, _)| JsString::from(n.as_str()))
        .collect())
}

/// What an interface that declares nothing has: each of the four below fills in its own.
const NONE: ProxyOperations = ProxyOperations {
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

const LIST_OPS: ProxyOperations = ProxyOperations {
    indexed_getter: Some(indexed_getter),
    indexed_setter: Some(indexed_setter),
    length: Some(length),
    ..NONE
};

const NAMES_OPS: ProxyOperations = ProxyOperations {
    named_getter: Some(named_getter),
    named_setter: Some(named_setter),
    named_deleter: Some(named_deleter),
    supported_names: Some(supported_names),
    ..NONE
};

const BOTH_OPS: ProxyOperations = ProxyOperations {
    indexed_getter: Some(indexed_getter),
    length: Some(length),
    named_getter: Some(named_getter),
    supported_names: Some(supported_names),
    unenumerable_named_properties: true,
    ..NONE
};

const OVERRIDE_OPS: ProxyOperations = ProxyOperations {
    named_getter: Some(named_getter),
    supported_names: Some(supported_names),
    override_builtins: true,
    ..NONE
};

// --- The natives of the world --------------------------------------------------------------------

/// `item(i)` of the prototype: the item of the collection that `this` is (it is the proxy), or `null`.
fn item(this: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let Some(collection) = unwrap_dom_value::<Collection>(this) else {
        return Err(JsNativeError::typ().with_message("not a Collection").into());
    };
    let index = args.get_or_undefined(0).to_u32(context)?;
    Ok(match collection.items.borrow().get(index as usize) {
        Some(item) => string(item),
        None => JsValue::null(),
    })
}

/// `addName(object, name, value)`: the collection gains a supported name, as when the page adds an element with it.
fn add_name(_: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let Some(collection) = unwrap_dom_value::<Collection>(args.get_or_undefined(0)) else {
        return Err(JsNativeError::typ().with_message("not a Collection").into());
    };
    let name = args.get_or_undefined(1).to_string(context)?;
    let value = args.get_or_undefined(2).to_string(context)?;
    collection
        .named
        .borrow_mut()
        .push((name.to_std_string_escaped(), value.to_std_string_escaped()));
    Ok(JsValue::undefined())
}

thread_local! {
    /// How often the getter of `size` and `length` was called as a function.
    static GETTER_CALLS: Cell<u32> = const { Cell::new(0) };
}

/// `getterCalls()`: what [`GETTER_CALLS`] counts.
fn getter_calls(_: &JsValue, _: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    Ok(GETTER_CALLS.get().into())
}

/// `size` of the prototype, and `length` of an interface with an indexed getter: the getter.
fn length_getter(this: &JsValue, _: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    GETTER_CALLS.set(GETTER_CALLS.get() + 1);
    let Some(collection) = unwrap_dom_value::<Collection>(this) else {
        return Err(JsNativeError::typ().with_message("not a Collection").into());
    };
    Ok((collection.items.borrow().len() as u32).into())
}

/// `whoami()` of the prototype: whether `this` is the object that the global `last` holds, which is the proxy.
fn identity(this: &JsValue, _: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    Ok(this.clone())
}

/// `makeList(items...)`, `makeNames("n=v", ...)`, `makeBoth`, `makeOverride`: a new collection, as its wrapper.
fn make(id: u16, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let mut items = Vec::new();
    let mut named = Vec::new();
    for value in args {
        let text = value.to_string(context)?.to_std_string_escaped();
        match text.split_once('=') {
            Some((name, value)) if id != LIST_ID => {
                named.push((name.to_owned(), value.to_owned()));
            },
            _ => items.push(text),
        }
    }
    let object = new_collection(
        id,
        &items.iter().map(String::as_str).collect::<Vec<_>>(),
        &named
            .iter()
            .map(|(n, v)| (n.as_str(), v.as_str()))
            .collect::<Vec<_>>(),
    );
    Ok(wrap_object(&*object, context).into())
}

fn make_list(_: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    make(LIST_ID, args, context)
}

fn make_names(_: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    make(NAMES_ID, args, context)
}

fn make_both(_: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    make(BOTH_ID, args, context)
}

fn make_override(_: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    make(OVERRIDE_ID, args, context)
}

/// Makes the current realm a world with the four interfaces: a prototype object for each (`item`, `length`,
/// `whoami`, and for `Override` also a method called `clash`, which a name of the same name shadows only there), the
/// handler for each, and the functions that make objects.
fn set_up_world(context: &mut Context, number: u32) -> JsResult<()> {
    install_world(context, number);
    for (id, operations) in [
        (LIST_ID, &LIST_OPS),
        (NAMES_ID, &NAMES_OPS),
        (BOTH_ID, &BOTH_OPS),
        (OVERRIDE_ID, &OVERRIDE_OPS),
    ] {
        let getter =
            FunctionObjectBuilder::new(context.realm(), NativeFunction::from_fn_ptr(length_getter))
                .build();
        let prototype = ObjectInitializer::new(context)
            .function(NativeFunction::from_fn_ptr(item), js_string!("item"), 1)
            .function(
                NativeFunction::from_fn_ptr(identity),
                js_string!("whoami"),
                0,
            )
            .function(
                NativeFunction::from_fn_ptr(identity),
                js_string!("clash"),
                0,
            )
            .accessor(
                js_string!("size"),
                Some(getter),
                None,
                Attribute::CONFIGURABLE,
            )
            .build();
        if operations.length.is_some() {
            let getter = FunctionObjectBuilder::new(
                context.realm(),
                NativeFunction::from_fn_ptr(length_getter),
            )
            .build();
            prototype.define_property_or_throw(
                js_string!("length"),
                PropertyDescriptor::builder().get(getter).configurable(true),
                context,
            )?;
        }
        set_world_prototype(context, id, &prototype);
        context.register_global_property(
            JsString::from(format!("Prototype{id}")),
            prototype,
            Attribute::all(),
        )?;
        proxy::create_proxy_handler(context, id, operations);
    }
    for (name, function) in [
        (
            "makeList",
            make_list as fn(&JsValue, &[JsValue], &mut Context) -> JsResult<JsValue>,
        ),
        ("makeNames", make_names),
        ("makeBoth", make_both),
        ("makeOverride", make_override),
        ("addName", add_name),
        ("getterCalls", getter_calls),
    ] {
        context.register_global_builtin_callable(
            JsString::from(name),
            0,
            NativeFunction::from_fn_ptr(function),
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

// --- Indexed properties --------------------------------------------------------------------------------

#[test]
fn an_index_reads_the_indexed_getter_and_an_index_out_of_range_is_undefined() {
    all_true(&[
        "const l = makeList('a', 'b', 'c'); l[0] === 'a' && l[2] === 'c'",
        "const l = makeList('a'); l[1] === undefined && l[4294967294] === undefined",
        "const l = makeList('a', 'b'); l['1'] === 'b' && l[1.0] === 'b' && l['01'] === undefined",
        "const l = makeList('a', 'b'); l.size === 2 && l.length === 2",
    ]);
}

#[test]
fn length_is_read_from_the_operation_while_the_getter_is_the_one_of_the_interface() {
    all_true(&[
        "var list = makeList('a', 'b'); var calls = getterCalls(); list.length === 2 && \
         (list[5] = 'f', list.length === 6) && getterCalls() === calls",
        // A list with names too.
        "var both = makeBoth('a', 'length=name'); var calls = getterCalls(); both.length === 1 && \
         getterCalls() === calls",
    ]);
}

#[test]
fn length_is_what_script_made_it() {
    all_true(&[
        // The object's own property, which goes again.
        "var list = makeList('a'); Object.defineProperty(list, 'length', { value: 7, configurable: true }); \
         var own = list.length; delete list.length; own === 7 && list.length === 1",
        // Another prototype: one with a property, one with none, a `Proxy` whose trap sees the read once.
        "var list = makeList('a'); Object.setPrototypeOf(list, { length: 8 }); list.length === 8",
        "var list = makeList('a'); Object.setPrototypeOf(list, null); list.length === undefined",
        "var seen = 0; var list = makeList('a'); Object.setPrototypeOf(list, new Proxy({}, \
         { get(t, k, r) { seen++; return r === list ? 9 : 0; } })); list.length === 9 && seen === 1",
        // A prototype that inherits the property: the general way calls the getter.
        "var list = makeList('a', 'b'); Object.setPrototypeOf(list, Object.create(Prototype1)); \
         var calls = getterCalls(); list.length === 2 && getterCalls() === calls + 1",
        // Another receiver gets the getter's answer about itself.
        "var list = makeList('a'); var other = makeList('a', 'b', 'c'); \
         Reflect.get(list, 'length', other) === 3",
        "var list = makeList('a'); try { Reflect.get(list, 'length', {}); false } catch (e) { e instanceof TypeError }",
        // The property of the prototype: changed, another accessor, gone, and put back.
        "var list = makeList('a'); var made = Object.getOwnPropertyDescriptor(Prototype1, 'length'); \
         var seen = []; \
         Object.defineProperty(Prototype1, 'length', { value: 4, configurable: true }); seen.push(list.length); \
         Object.defineProperty(Prototype1, 'length', { get() { return this === list ? 5 : 0; } }); \
         seen.push(list.length); delete Prototype1.length; seen.push(list.length); \
         Object.defineProperty(Prototype1, 'length', made); \
         var calls = getterCalls(); seen.push(list.length, getterCalls() - calls); \
         String(seen) === '4,5,,1,0'",
    ]);
}

/// The members of `List` in [`with_a_late_list`].
const LATE_MEMBERS: &[Member] = &[
    Member {
        name: "item",
        length: 1,
        function: Function::Method(item),
        attributes: Attributes::OPERATION,
        condition: None,
    },
    Member {
        name: "length",
        length: 0,
        function: Function::Accessor {
            getter: length_getter,
            setter: None,
        },
        attributes: Attributes::OPERATION,
        condition: None,
    },
];

/// Evaluates `code` in a page whose `List` is made as the generated bindings make an interface, so that its members
/// are made at their first use. None is made before the script runs, which must give `true`.
#[track_caller]
fn with_a_late_list(code: &'static str) {
    in_a_page(move |worlds, cx| {
        let target = NonNull::new(worlds.globals[0].get()).expect("a global");
        let mut realm = AutoRealm::new(cx, target);
        let global = js::interop::context(&mut realm).global_object();
        let spec = InterfaceSpec {
            name: "List",
            prototype_id: LIST_ID,
            constructor_id: None,
            parent_prototype: None,
            base: PrototypeBase::Object,
            parent_interface: None,
            members: LATE_MEMBERS,
            static_members: &[],
            constants: &[],
            has_interface_object: true,
            length: 0,
            constructor: None,
            factory_functions: &[],
        };
        create_interface(&mut realm, &global, &spec);
        proxy::create_proxy_handler(&mut *realm, LIST_ID, &LIST_OPS);
        assert!(!testing::member_is_made(&mut *realm, LIST_ID, "length"));
        drop(realm);
        assert!(worlds.check(cx, 0, code), "false: {code}");
    });
}

#[test]
fn length_is_read_from_the_operation_when_the_members_are_made_at_first_use() {
    // The first read makes the members and is short already.
    with_a_late_list(
        "const list = makeList('a', 'b'); const calls = getterCalls(); \
         list.length === 2 && list.length === 2 && getterCalls() === calls",
    );
    // The members are made by something else.
    with_a_late_list(
        "const list = makeList('a', 'b'); const calls = getterCalls(); \
         list.item(1) === 'b' && list.length === 2 && getterCalls() === calls",
    );
}

#[test]
fn length_is_what_script_made_it_before_it_was_read() {
    // The getter that counts is the one that the members were made with, not the one that the first read finds.
    with_a_late_list(
        "Object.defineProperty(List.prototype, 'length', { get() { return 5; } }); makeList('a').length === 5",
    );
    with_a_late_list("delete List.prototype.length; makeList('a').length === undefined");
}

#[test]
fn length_of_a_list_of_another_realm_is_the_getter_s() {
    let report = testing::on_a_thread_of_its_own(|| {
        let mut runtime = Runtime::new(engine_handle());
        let cx = runtime.cx();
        let worlds = Worlds::new(cx, 2);
        let list = worlds.run(cx, 0, |context| {
            let object = new_collection(LIST_ID, &["a", "b"], &[]);
            wrap_object(&*object, context)
        });
        worlds.run(cx, 1, |context| {
            context
                .register_global_property(js_string!("theirs"), list, Attribute::all())
                .expect("a global");
        });
        let check = "var calls = getterCalls(); theirs.length === 2 && getterCalls() === calls + 1";
        assert!(worlds.check(cx, 1, check), "false: {check}");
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
fn in_and_has_own_property_ask_the_indexed_getter() {
    all_true(&[
        "const l = makeList('a', 'b'); 0 in l && 1 in l && !(2 in l) && !(-1 in l)",
        "const l = makeList('a', 'b'); l.hasOwnProperty(0) && l.hasOwnProperty('1') && !l.hasOwnProperty(2)",
        "const l = makeList('a'); 'item' in l && !l.hasOwnProperty('item') && 'size' in l",
        "const l = makeList('a'); Object.hasOwn(l, 0) && !Object.hasOwn(l, 'x')",
        // `in` on a name that only the prototype has: asked of the prototype chain, as for any object.
        "const l = makeList(); 'toString' in l && 'whoami' in l",
    ]);
}

#[test]
fn the_own_property_of_an_index_is_a_configurable_enumerable_data_property() {
    all_true(&[
        "const d = Object.getOwnPropertyDescriptor(makeList('a'), 0); d.value === 'a' && d.enumerable && d.configurable && d.writable",
        // No setter: not writable.
        "const d = Object.getOwnPropertyDescriptor(makeBoth('a'), 0); d.value === 'a' && d.enumerable && d.configurable && !d.writable",
        "Object.getOwnPropertyDescriptor(makeList('a'), 1) === undefined",
        "Object.getOwnPropertyDescriptor(makeList('a'), 'item') === undefined",
    ]);
}

#[test]
fn own_keys_are_the_indices_in_ascending_order_then_the_names_then_what_script_put_on_the_object() {
    all_true(&[
        "const l = makeList('a', 'b', 'c'); JSON.stringify(Object.keys(l)) === '[\"0\",\"1\",\"2\"]'",
        "const l = makeList('a', 'b'); l.x = 1; l.y = 2; l[Symbol.for('s')] = 3; \
         JSON.stringify(Reflect.ownKeys(l).map(String)) === '[\"0\",\"1\",\"x\",\"y\",\"Symbol(s)\"]'",
        "const n = makeNames('b=2', 'a=1'); n.z = 0; JSON.stringify(Object.keys(n)) === '[\"b\",\"a\",\"z\"]'",
        "const b = makeBoth('p', 'q', 'n=1'); b.e = 0; \
         JSON.stringify(Reflect.ownKeys(b)) === '[\"0\",\"1\",\"n\",\"e\"]'",
        // Enumeration skips what is not enumerable: the names of `[LegacyUnenumerableNamedProperties]`.
        "const b = makeBoth('p', 'q', 'n=1'); b.e = 0; JSON.stringify(Object.keys(b)) === '[\"0\",\"1\",\"e\"]'",
        "const b = makeBoth('p', 'n=1'); const seen = []; for (const k in b) seen.push(k); \
         JSON.stringify(seen) === '[\"0\"]'",
        "const l = makeList('a', 'b'); JSON.stringify(Object.entries(l)) === '[[\"0\",\"a\"],[\"1\",\"b\"]]'",
    ]);
}

#[test]
fn an_indexed_setter_sets_and_a_missing_one_refuses() {
    all_true(&[
        "const l = makeList('a', 'b'); l[1] = 'x'; l[1] === 'x' && l.size === 2",
        "const l = makeList('a'); l[3] = 7; l[3] === '7' && l.size === 4 && l[1] === ''",
        "const l = makeList('a'); l['0'] = 'y'; l[0] === 'y'",
        // Without a setter assignment is ignored in sloppy code and throws in strict code.
        "const b = makeBoth('a'); b[0] = 'z'; b[0] === 'a'",
        "const b = makeBoth('a'); try { (function () { 'use strict'; b[0] = 'z'; })(); false } catch (e) { e instanceof TypeError }",
        "const b = makeBoth('a'); b[7] = 'z'; b[7] === undefined && !(7 in b)",
        // The setter is for the object itself: with another receiver, the property is made on that one.
        "const l = makeList('a'), o = {}; Reflect.set(l, 0, 'r', o) === true && l[0] === 'a' && o[0] === 'r'",
        "const l = makeList('a'), o = Object.create(l); o[0] = 'r'; l[0] === 'a' && Object.hasOwn(o, 0) && o[0] === 'r'",
    ]);
}

#[test]
fn define_property_at_an_index_calls_the_setter_for_a_data_descriptor_and_refuses_anything_else() {
    all_true(&[
        "const l = makeList('a'); Object.defineProperty(l, 0, { value: 'v' }); l[0] === 'v'",
        "const l = makeList('a'); Object.defineProperty(l, 2, { value: 'w', enumerable: true, configurable: true, writable: true }); l[2] === 'w'",
        "const l = makeList('a'); try { Object.defineProperty(l, 0, { get() { return 1; } }); false } catch (e) { e instanceof TypeError }",
        "const b = makeBoth('a'); try { Object.defineProperty(b, 0, { value: 'v' }); false } catch (e) { e instanceof TypeError }",
        "const l = makeList('a'); Reflect.defineProperty(l, 0, { value: 'v' }) === true && l[0] === 'v'",
        "const b = makeBoth('a'); Reflect.defineProperty(b, 0, { value: 'v' }) === false && b[0] === 'a'",
        "const l = makeList('a'); Reflect.set(l, 0, 'r') === true && l[0] === 'r'",
        // WebIDL calls the setter whatever the descriptor says of the attributes (a `Proxy` could not).
        "const l = makeList('a'); Object.defineProperty(l, 0, { value: 'v', configurable: false }); l[0] === 'v' && Object.getOwnPropertyDescriptor(l, 0).configurable",
        "const l = makeList('a'); Reflect.defineProperty(l, 0, { get: undefined }) === false && l[0] === 'a'",
        "const b = makeBoth('a'); Reflect.set(b, 0, 'r') === false",
    ]);
}

#[test]
fn delete_at_an_index_refuses_what_is_supported_and_allows_what_is_not() {
    all_true(&[
        "const l = makeList('a'); delete l[0] === false && l[0] === 'a'",
        "const l = makeList('a'); delete l[1] === true",
        "const l = makeList('a'); Reflect.deleteProperty(l, 0) === false && Reflect.deleteProperty(l, 5) === true",
        "const l = makeList('a'); try { (function () { 'use strict'; delete l[0]; })(); false } catch (e) { e instanceof TypeError }",
    ]);
}

// --- Named properties ------------------------------------------------------------------------------------

#[test]
fn a_name_reads_the_named_getter_and_a_missing_one_is_undefined() {
    all_true(&[
        "const n = makeNames('a=1', 'b=2'); n.a === '1' && n['b'] === '2' && n.c === undefined",
        "const n = makeNames('a=1'); 'a' in n && !('c' in n) && n.hasOwnProperty('a') && !n.hasOwnProperty('c')",
        // An index of an interface that has no indexed getter is a name.
        "const n = makeNames('0=zero'); n[0] === 'zero' && 0 in n && JSON.stringify(Object.keys(n)) === '[\"0\"]'",
        // An interface that has an indexed getter does not read an index as a name.
        "const b = makeBoth('p', '1=one'); b[1] === undefined && b['1'] === undefined",
    ]);
}

#[test]
fn the_own_property_of_a_name_is_a_configurable_data_property_enumerable_unless_the_interface_says_not()
 {
    all_true(&[
        "const d = Object.getOwnPropertyDescriptor(makeNames('a=1'), 'a'); d.value === '1' && d.enumerable && d.configurable && d.writable",
        // No named setter: not writable; `[LegacyUnenumerableNamedProperties]`: not enumerable.
        "const d = Object.getOwnPropertyDescriptor(makeBoth('x', 'a=1'), 'a'); d.value === '1' && !d.enumerable && d.configurable && !d.writable",
        "Object.getOwnPropertyDescriptor(makeNames('a=1'), 'b') === undefined",
        "const b = makeBoth('x', 'a=1'); Object.getOwnPropertyNames(b).join() === '0,a' && Object.keys(b).join() === '0'",
    ]);
}

#[test]
fn a_named_setter_sets_and_a_named_deleter_deletes() {
    all_true(&[
        "const n = makeNames('a=1'); n.a = 'x'; n.b = 'y'; n.a === 'x' && n.b === 'y' && JSON.stringify(Object.keys(n)) === '[\"a\",\"b\"]'",
        "const n = makeNames('a=1'); n['c'] = 3; n.c === '3' && !Object.hasOwn(n, 'toString')",
        "const n = makeNames('a=1', 'b=2'); delete n.a === true && n.a === undefined && !('a' in n) && Object.keys(n).join() === 'b'",
        "const n = makeNames('a=1'); delete n.zzz === true",
        "const n = makeNames('a=1'), o = {}; Reflect.set(n, 'a', 'r', o) === true && n.a === '1' && o.a === 'r'",
        // Without a setter: refused, and `Object.defineProperty` throws.
        "const b = makeBoth('x', 'a=1'); b.a = 'q'; b.a === '1'",
        "const b = makeBoth('x', 'a=1'); try { Object.defineProperty(b, 'a', { value: 'q' }); false } catch (e) { e instanceof TypeError }",
        "const b = makeBoth('x', 'a=1'); delete b.a === false && b.a === '1'",
        // A name that is not supported is an ordinary property.
        "const b = makeBoth('x', 'a=1'); b.fresh = 1; Object.getOwnPropertyDescriptor(b, 'fresh').value === 1 && b.fresh === 1",
        "const n = makeNames(); Object.defineProperty(n, 'p', { value: 'v' }); n.p === 'v' && n.hasOwnProperty('p')",
    ]);
}

#[test]
fn a_property_of_the_prototype_chain_hides_a_name_unless_the_interface_overrides_built_ins() {
    all_true(&[
        // `item` is a method of the prototype: not shadowed by a name of the same name.
        "const n = makeNames('item=name'); typeof n.item === 'function' && !n.hasOwnProperty('item')",
        "const n = makeNames('item=name'); !Object.keys(n).includes('item') && Object.getOwnPropertyDescriptor(n, 'item') === undefined",
        // `[LegacyOverrideBuiltIns]`: the name wins.
        "const o = makeOverride('item=name', 'clash=c'); o.item === 'name' && o.clash === 'c' && o.hasOwnProperty('item')",
        "const o = makeOverride('item=name'); Object.keys(o).includes('item')",
        // Both: a name that nothing hides is read.
        "const o = makeOverride('free=f'); o.free === 'f'",
    ]);
}

#[test]
fn defining_over_a_supported_name_without_a_named_setter_is_refused_also_with_override_built_ins() {
    all_true(&[
        // Without a named setter, a name that the object supports cannot be defined over (WebIDL's
        // [[DefineOwnProperty]]: "if creating is false and O does not implement an interface with a named
        // property setter, then return false"), and `Object.defineProperty` throws a `TypeError` for it.
        "const o = makeOverride('x=name'); let thrown = false; \
         try { Object.defineProperty(o, 'x', { value: 'own', configurable: true }); } catch (e) { thrown = e instanceof TypeError; } \
         thrown && o.x === 'name'",
        // A name that is not supported is an ordinary property of the object.
        "const n = makeNames(); n.fresh = 'a'; n.fresh = 'b'; n.fresh === 'b'",
    ]);
}

/// The object's own properties come first in WebIDL's named property visibility, before `[LegacyOverrideBuiltIns]`
/// is looked at: a property that is not configurable on the target (as the unforgeable `location` of `Document` is,
/// which an element named `location` supports as a name) cannot be hidden by a name of the same key. Here one is
/// put on the target by hand, for interfaces that override built-ins and for ones that do not.
#[test]
fn an_own_property_of_the_object_hides_a_supported_name_also_with_override_built_ins() {
    for (id, kind) in [
        (OVERRIDE_ID, "overriding"),
        (NAMES_ID, "plain"),
        (BOTH_ID, "both"),
    ] {
        in_a_page(move |worlds, cx| {
            worlds.run(cx, 0, |context| {
                let object = new_collection(id, &["a"], &[("fixed", "name"), ("other", "o")]);
                let wrapper = wrap_object(&*object, context);
                let target = proxy::proxy_target(&wrapper).expect("a proxy");
                target
                    .define_property_or_throw(
                        js_string!("fixed"),
                        boa_engine::property::PropertyDescriptor::builder()
                            .value(1)
                            .writable(false)
                            .enumerable(true)
                            .configurable(false),
                        context,
                    )
                    .expect("a new property");
                context
                    .register_global_property(js_string!("fixed"), wrapper, Attribute::all())
                    .expect("a global");
            });
            for check in [
                // The own property wins over the supported name.
                "fixed.fixed === 1",
                "fixed.hasOwnProperty('fixed') && 'fixed' in fixed",
                // The descriptor is the target's, so it is not configurable: the proxy invariant holds.
                "const d = Object.getOwnPropertyDescriptor(fixed, 'fixed'); d.value === 1 && d.configurable === false && d.writable === false",
                // The key is listed once.
                "Reflect.ownKeys(fixed).filter(k => k === 'fixed').length === 1",
                // The name next to it is still a name.
                "fixed.other === 'o'",
                // The name does not reach the property: it is not deleted or defined over.
                "Reflect.deleteProperty(fixed, 'fixed') === false && fixed.fixed === 1",
                "Reflect.defineProperty(fixed, 'fixed', { value: 3 }) === false && fixed.fixed === 1",
            ] {
                assert!(worlds.check(cx, 0, check), "{kind}: false: {check}");
            }
            // Writing: without a named setter the set is refused. With one, WebIDL's [[Set]] calls the setter for
            // every string key whatever the object has (the spec does not ask about visibility there), so a
            // property that cannot be written would break the proxy invariant; no interface has both.
            if id != NAMES_ID {
                let check = "Reflect.set(fixed, 'fixed', 2) === false && fixed.fixed === 1";
                assert!(worlds.check(cx, 0, check), "{kind}: false: {check}");
            }
        });
    }
}

/// An own property that script added while the name was not supported keeps winning once the name is supported
/// (`addName` models the page adding an element with that name), until script deletes it.
#[test]
fn an_own_property_that_script_added_still_hides_a_name_that_becomes_supported() {
    all_true(&[
        "const o = makeOverride(); o.fixed = 'own'; addName(o, 'fixed', 'name'); \
         o.fixed === 'own' && Object.getOwnPropertyDescriptor(o, 'fixed').value === 'own' && o.hasOwnProperty('fixed')",
        "const o = makeOverride(); o.fixed = 'own'; addName(o, 'fixed', 'name'); \
         Reflect.ownKeys(o).filter(k => k === 'fixed').length === 1",
        // Once script takes its property away, the name shows through.
        "const o = makeOverride(); o.fixed = 'own'; addName(o, 'fixed', 'name'); \
         delete o.fixed; o.fixed === 'name' && Reflect.ownKeys(o).filter(k => k === 'fixed').length === 1",
        // A name that was supported first is a name, and script cannot add a property over it.
        "const o = makeOverride('fixed=name'); o.fixed = 'own'; o.fixed === 'name'",
    ]);
}

// --- The expando properties, the prototype chain and `this` ------------------------------------------------

#[test]
fn script_can_put_properties_on_the_object_and_take_them_off() {
    all_true(&[
        "const l = makeList('a'); l.foo = 1; l.foo === 1 && l.hasOwnProperty('foo') && 'foo' in l",
        "const l = makeList('a'); l.foo = 1; delete l.foo === true && l.foo === undefined && !('foo' in l)",
        "const l = makeList('a'); Object.defineProperty(l, 'bar', { get() { return this === l; }, configurable: true }); l.bar === true",
        "const l = makeList('a'); l.foo = 1; const d = Object.getOwnPropertyDescriptor(l, 'foo'); d.value === 1 && d.writable && d.enumerable && d.configurable",
        "const l = makeList('a'); Object.defineProperty(l, 'hid', { value: 1 }); !Object.keys(l).includes('hid') && Object.getOwnPropertyNames(l).includes('hid')",
        "const l = makeList('a'); l[Symbol.iterator] = 5; l[Symbol.iterator] === 5",
        // What one object has the other has not.
        "const a = makeList('a'); const b = makeList('a'); a.foo = 1; b.foo === undefined",
    ]);
}

#[test]
fn a_property_that_script_puts_on_the_prototype_is_seen_through_the_proxy() {
    all_true(&[
        "const l = makeList('a'); Prototype1.extra = 'e'; l.extra === 'e' && 'extra' in l",
        "const l = makeList('a'); Object.defineProperty(Prototype1, 'me', { get() { return this === l; }, configurable: true }); l.me === true",
        // A setter on the prototype is called with the proxy as `this`.
        "const l = makeList('a'); let got; Object.defineProperty(Prototype1, 'sink', { set(v) { got = this === l; }, configurable: true }); l.sink = 1; got === true",
        // An indexed read does not go to the prototype, and an unsupported index stays undefined.
        "const l = makeList('a'); Prototype1[5] = 'proto'; l[5] === 'proto'",
    ]);
}

#[test]
fn a_method_called_on_the_proxy_finds_its_object() {
    all_true(&[
        "const l = makeList('a', 'b'); l.item(1) === 'b' && l.item(5) === null",
        "const l = makeList('a', 'b'); Prototype1.item.call(l, 0) === 'a'",
        "const l = makeList('a', 'b'); Reflect.apply(Prototype1.item, l, [1]) === 'b'",
        // The getter sees through the proxy as well.
        "const l = makeList('a', 'b', 'c'); l.size === 3 && Object.getOwnPropertyDescriptor(Prototype1, 'size').get.call(l) === 3",
        // `this` of a method is the proxy script has, not an object behind it.
        "const l = makeList('a'); l.whoami() === l",
        // An object that is not a collection is refused.
        "const l = makeList('a'); try { Prototype1.item.call({}, 0); false } catch (e) { e instanceof TypeError }",
        "try { Prototype1.item.call(new Proxy({}, {}), 0); false } catch (e) { e instanceof TypeError }",
    ]);
}

#[test]
fn the_proxy_is_the_same_object_each_time_and_has_the_prototype_of_its_interface() {
    all_true(&[
        "const l = makeList('a'); Object.getPrototypeOf(l) === Prototype1",
        "const n = makeNames(); Object.getPrototypeOf(n) === Prototype2 && Prototype2 !== Prototype1",
        "const l = makeList('a'); l instanceof Object && typeof l === 'object' && !Array.isArray(l)",
        // `Object.prototype.toString` and JSON read the properties through the traps.
        "const l = makeList('a', 'b'); JSON.stringify(l) === '{\"0\":\"a\",\"1\":\"b\"}'",
        "const l = makeList('a'); Object.getOwnPropertySymbols(l).length === 0 && Reflect.ownKeys(l).length === 1",
    ]);
}

#[test]
fn the_operations_run_in_the_realm_of_the_object_whoever_asks() {
    let report = testing::on_a_thread_of_its_own(|| {
        let mut runtime = Runtime::new(engine_handle());
        let cx = runtime.cx();
        let worlds = Worlds::new(cx, 2);
        let list = worlds.run(cx, 0, |context| {
            let object = new_collection(LIST_ID, &["the realm", "an error"], &[]);
            let own = context.global_object();
            (wrap_object(&*object, context), own)
        });
        worlds.run(cx, 1, |context| {
            let (list, its_global) = list;
            for (name, object) in [("list", list), ("itsGlobal", its_global)] {
                context
                    .register_global_property(JsString::from(name), object, Attribute::all())
                    .expect("a global");
            }
            let asking = context.realm().clone();
            for check in [
                "itsGlobal !== globalThis",
                "list[0] === itsGlobal",
                "Reflect.get(list, 0) === itsGlobal",
                "Object.getOwnPropertyDescriptor(list, 0).value === itsGlobal",
                "Array.prototype.indexOf.call({ __proto__: list, length: 1 }, itsGlobal) === 0",
                "let caught; try { list[1]; } catch (error) { caught = error; } caught instanceof itsGlobal.TypeError",
            ] {
                let value = context
                    .eval(Source::from_bytes(&format!("{{ {check} }}")))
                    .expect("the script runs");
                assert_eq!(value.as_boolean(), Some(true), "false: {check}");
                // Also after an operation that threw.
                assert!(*context.realm() == asking, "the realm is another: {check}");
            }
        });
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
fn asking_for_the_class_of_the_object_runs_no_script() {
    in_a_page(|worlds, cx| {
        worlds.eval(
            cx,
            "globalThis.asked = 0; globalThis.list = makeList('a'); \
             Object.defineProperty(Prototype1, Symbol.toStringTag, { get() { asked++; return 'List'; } });",
        );
        let list = worlds.run(cx, 0, |context| {
            context
                .eval(Source::from_bytes("list"))
                .expect("the script runs")
                .as_object()
                .expect("an object")
        });
        rooted!(&in(cx) let list = js::interop::object_to_pointer(cx, &list));
        let mut class = ESClass::Object;
        // SAFETY: the handle holds a live object, and `class` can be written.
        assert!(unsafe { GetBuiltinClass(cx, list.handle(), &mut class) });
        assert!(class == ESClass::Other);
        assert!(worlds.check(
            cx,
            0,
            "asked === 0 && String(list) === '[object List]' && asked === 1"
        ));
    });
}

#[test]
fn a_wrapper_is_one_proxy_for_the_life_of_its_dom_object_and_knows_its_world_and_realm() {
    in_a_page(|worlds, cx| {
        worlds.run(cx, 0, |context| {
            let object = new_collection(LIST_ID, &["a"], &[]);
            let first = wrap_object(&*object, context);
            let second = wrap_object(&*object, context);
            assert!(
                JsObject::equals(&first, &second),
                "the same proxy each time"
            );
            assert_eq!(
                wrap(&*object, context),
                js::interop::object_to_pointer_in(context, &first)
            );
            // The proxy has no data of its own; the world and the realm are read through it, and `unwrap_dom`.
            assert_eq!(wrapper_world(&first), Some(0));
            assert_eq!(wrapper_realm(&first), Some(context.realm().clone()));
            let found = unwrap_dom::<Collection>(&first).expect("unwrap sees through the proxy");
            assert!(std::ptr::eq(&*found, &*object));
            assert!(unwrap_dom::<Collection>(&JsObject::with_null_proto()).is_none());
            // The target is the wrapper that has the data, and it is not the proxy.
            let target = proxy::proxy_target(&first).expect("a proxy of a wrapper");
            assert!(!JsObject::equals(&target, &first));
            assert!(proxy::proxy_target(&target).is_none());
        });
    });
}

// --- The invariants --------------------------------------------------------------------------------------------

#[test]
fn prevent_extensions_seal_and_freeze_throw() {
    all_true(&[
        "const l = makeList('a'); try { Object.preventExtensions(l); false } catch (e) { e instanceof TypeError }",
        "const l = makeList('a'); try { Object.seal(l); false } catch (e) { e instanceof TypeError }",
        "const l = makeList('a'); try { Object.freeze(l); false } catch (e) { e instanceof TypeError }",
        "const l = makeList('a'); Reflect.preventExtensions(l) === false && Object.isExtensible(l)",
    ]);
}

#[test]
fn a_circle_of_prototypes_through_the_object_is_refused() {
    all_true(&[
        // Itself, and itself behind an ordinary object: refused in each of the three ways, and nothing has changed.
        "globalThis.list = makeList('a'); globalThis.first = Object.getPrototypeOf(list); true",
        "!Reflect.setPrototypeOf(list, list) && !Reflect.setPrototypeOf(list, Object.create(Object.create(list)))",
        "(() => { try { Object.setPrototypeOf(list, list); } catch (e) { return e instanceof TypeError; } })()",
        "(() => { try { list.__proto__ = list; } catch (e) { return e instanceof TypeError; } })()",
        "Object.getPrototypeOf(list) === first && list.unknown === undefined && !('unknown' in list)",
        // An ordinary object, and another such object, with the list on the way.
        "globalThis.plain = {}; Reflect.setPrototypeOf(list, plain) && !Reflect.setPrototypeOf(plain, list)",
        "!Reflect.setPrototypeOf(plain, Object.create(list)) && plain.unknown === undefined",
        "globalThis.names = makeNames('x=1'); Reflect.setPrototypeOf(names, list) && !Reflect.setPrototypeOf(plain, names)",
        "!Reflect.setPrototypeOf(list, names) && names.unknown === undefined && names[0] === 'a' && names.x === '1'",
        // What makes no circle is taken as before, and a chain that is taken apart is none.
        "Reflect.setPrototypeOf(list, null) && Reflect.setPrototypeOf(plain, names) && plain.x === '1'",
        "Reflect.setPrototypeOf(plain, null) && Reflect.setPrototypeOf(list, first) && list.size === 1",
    ]);
}

#[test]
fn a_property_that_is_not_configurable_on_the_target_is_listed_kept_and_cannot_be_deleted() {
    // The unforgeable members of issue 16 are such properties; here one is put on the target by hand.
    in_a_page(|worlds, cx| {
        worlds.run(cx, 0, |context| {
            let object = new_collection(LIST_ID, &["a", "b"], &[]);
            let wrapper = wrap_object(&*object, context);
            let target = proxy::proxy_target(&wrapper).expect("a proxy");
            target
                .define_property_or_throw(
                    js_string!("fixed"),
                    boa_engine::property::PropertyDescriptor::builder()
                        .value(1)
                        .writable(false)
                        .enumerable(true)
                        .configurable(false),
                    context,
                )
                .expect("a new property");
            context
                .register_global_property(js_string!("fixed"), wrapper, Attribute::all())
                .expect("a global");
        });
        for check in [
            "JSON.stringify(Reflect.ownKeys(fixed)) === '[\"0\",\"1\",\"fixed\"]'",
            "fixed.fixed === 1 && Object.getOwnPropertyDescriptor(fixed, 'fixed').configurable === false",
            "Reflect.deleteProperty(fixed, 'fixed') === false",
            "try { (function () { 'use strict'; delete fixed.fixed; })(); false } catch (e) { e instanceof TypeError }",
            "Reflect.defineProperty(fixed, 'fixed', { value: 2 }) === false",
            "try { Object.defineProperty(fixed, 'fixed', { get() {} }); false } catch (e) { e instanceof TypeError }",
            "Reflect.set(fixed, 'fixed', 3) === false && fixed.fixed === 1",
            "'fixed' in fixed && fixed.hasOwnProperty('fixed')",
            // The properties of the interface go on beside it.
            "fixed[0] === 'a' && Object.keys(fixed).join() === '0,1,fixed'",
        ] {
            assert!(worlds.check(cx, 0, check), "false: {check}");
        }
    });
}

#[test]
fn a_long_script_over_every_trap_meets_no_invariant() {
    // Every operation of ECMAScript on each of the four interfaces, written so that a `TypeError` from a trap
    // that breaks an invariant would end the script: it is not caught.
    in_a_page(|worlds, cx| {
        worlds.eval(
            cx,
            r#"
            const subjects = [
                makeList('a', 'b', 'c'),
                makeNames('x=1', 'y=2', 'item=3'),
                makeBoth('p', 'q', 'n=1', 'size=9'),
                makeOverride('item=1', 'size=2', 'free=3'),
            ];
            const keys = [0, 1, 2, 9, '0', 'x', 'y', 'n', 'item', 'size', 'free', 'zzz', 'toString', Symbol.iterator, Symbol.for('k')];
            for (const o of subjects) {
                for (const k of keys) {
                    o[k]; k in o; Object.getOwnPropertyDescriptor(o, k); Object.hasOwn(o, k);
                    Reflect.get(o, k); Reflect.has(o, k); Reflect.getOwnPropertyDescriptor(o, k);
                    Reflect.set(o, k, 'v'); Reflect.defineProperty(o, k, { value: 'd', configurable: true });
                    Reflect.deleteProperty(o, k);
                    // A getter of the prototype with another receiver is the model's own `TypeError`: the only one
                    // that this script may meet.
                    try { Reflect.set(o, k, 'w', {}); Reflect.get(o, k, {}); } catch (e) { if (e.message !== 'not a Collection') throw e; }
                }
                Object.keys(o); Object.values(o); Object.entries(o); Object.getOwnPropertyNames(o);
                Object.getOwnPropertySymbols(o); Reflect.ownKeys(o); JSON.stringify(o);
                for (const k in o) { o[k]; }
                Object.getPrototypeOf(o); Object.isExtensible(o); Object.isFrozen(o); Object.isSealed(o);
                Object.assign({}, o); ({ ...o });
                Object.setPrototypeOf(o, Object.getPrototypeOf(o));
            }
            "#,
        );
    });
}

// --- Collection ---------------------------------------------------------------------------------------------------

#[test]
fn a_collection_keeps_its_properties_and_proxies_through_collections() {
    in_a_page(|worlds, cx| {
        worlds.eval(
            cx,
            "globalThis.kept = makeList('a', 'b'); kept.mark = 'm'; globalThis.names = makeNames('a=1'); names.mark = 'n';",
        );
        for _ in 0..3 {
            boa_engine::gc::force_collect();
        }
        for check in [
            "kept.mark === 'm' && kept[1] === 'b' && kept.size === 2 && kept.item(0) === 'a'",
            "names.mark === 'n' && names.a === '1'",
            "JSON.stringify(Reflect.ownKeys(kept)) === '[\"0\",\"1\",\"mark\"]'",
        ] {
            assert!(worlds.check(cx, 0, check), "false: {check}");
        }
        // The objects are made again after a collection and go on being the same one each time they are asked for.
        worlds.eval(cx, "globalThis.again = makeList('z'); again.t = 1;");
        boa_engine::gc::force_collect();
        assert!(worlds.check(cx, 0, "again.t === 1 && again[0] === 'z'"));
    });
}

#[test]
fn a_proxy_that_script_dropped_goes_with_its_object() {
    in_a_page(|worlds, cx| {
        for _ in 0..50 {
            worlds.eval(cx, "makeList('a', 'b', 'c').x = 1; makeNames('a=1').y = 2;");
        }
        boa_engine::gc::force_collect();
        assert_eq!(
            js::dom::live_wrappers().expect("a debug build counts wrappers"),
            0,
            "a wrapper outlives its proxy"
        );
    });
}

#[test]
fn a_function_that_script_puts_on_object_prototype_is_not_a_trap() {
    // The handler of each interface has no prototype: `Object.prototype` is not asked for the traps that the
    // handler does not have (`isExtensible`, `getPrototypeOf`, ...), so what script puts there is not run.
    all_true(&[
        "for (const name of ['getPrototypeOf', 'setPrototypeOf', 'isExtensible', 'apply', 'construct']) \
           Object.prototype[name] = function () { throw new Error('a trap: ' + name); }; \
         const l = makeList('a', 'b'); const n = makeNames('x=1'); \
         Object.isExtensible(l) && Object.getPrototypeOf(l) === Prototype1 && l[1] === 'b' \
         && Object.isExtensible(n) && Object.getPrototypeOf(n) === Prototype2 && n.x === '1'",
    ]);
}
