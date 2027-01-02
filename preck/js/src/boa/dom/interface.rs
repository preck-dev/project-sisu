// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The prototype object of an interface, made from a table of members, and the frame that a generated native
//! function runs in (milestone 3, issue 9 of `docs/design/boa-swap/milestone-3.md`, decision D5).
//!
//! # The table
//!
//! The binding generator writes, for each interface, a table of [`Member`]s in the order of SpiderMonkey's
//! `JSFunctionSpec` and `JSPropertySpec` arrays (the methods, then the attributes): a name, a length, the
//! function pointer or pointers, the attributes of the property, and a condition. [`define_members`] puts them
//! on an object of a realm and [`prototype_object`] makes the prototype object from them, with
//! `FunctionObjectBuilder` for each function and a property descriptor for each member. Nothing here knows of
//! `Globals`, of preferences or of the secure context: a member's condition is a function pointer that is given
//! the context, the object that the member is defined on and the global, and says whether the member is defined
//! in this realm. The generator writes the function, over `script_bindings`'s `Guard` (issue 10).
//!
//! # The objects of an interface (issue 10)
//!
//! [`create_interface`] makes, in the current realm, what WebIDL says an interface has: the prototype object
//! (`constructor`, `Symbol.toStringTag`, the members and the constants), the interface object (`name`, `length`,
//! `prototype`, the static members and the constants; a function that is a constructor and that throws
//! `TypeError` until the interface has one), the chain of prototypes between interface objects and between
//! prototype objects, and the two tables of the world (`set_world_prototype`, `set_world_interface_object`), so
//! that `wrap` and `GetProtoObject` find them. [`create_callback_interface_object`] and
//! [`create_namespace_object`] make the objects of the other two kinds of interface. Every one of them is
//! defined on the global at the end. An interface is made when a script first names it or one of its objects is first
//! wrapped (`js::dom::defer_interfaces`, issue 2679). **The function objects of a prototype object's members are made
//! later still** (issue 2485): all of one prototype object at once, when script or the host first asks that object
//! for a property (`boa_engine::object::late`), so an interface of which a page only uses the name has none. Which
//! members there are is decided with the rest, when the realm gets the interface. The members of
//! interface objects, namespaces and global objects and the `[LegacyUnforgeable]` ones are made at once.
//!
//! What a member is, by WebIDL: an operation is a method (writable, enumerable, configurable) whose `name` is
//! the operation's and whose `length` is the number of its required arguments; an attribute is an accessor
//! (enumerable, configurable) whose getter is named `get x` and has length 0 and whose setter, if the attribute
//! is not readonly, is named `set x` and has length 1.
//!
//! # The frame
//!
//! A generated native function is a `NativeFunctionPointer`, `fn(&JsValue, &[JsValue], &mut Context) ->
//! JsResult<JsValue>`, which has no `JSContext`. [`native_call`] is the step from it to code that takes
//! `&mut JSContext`: it makes the `JSContext` (`js::context::in_native_function`, issue 3), runs the body
//! under `js::panic::wrap_panic`, and turns an exception that the body left pending into the error that the
//! function returns. **What a Rust panic does at this boundary:** the panic does not unwind into Boa. It is
//! caught, its payload is kept on the thread (`js::panic`, as `mozjs`'s glue keeps it), and the native function
//! returns Boa's `PanicError`, which is an engine error that script cannot catch: no `catch` and no `finally`
//! runs, the script stops, and the panic is resumed (`js::panic::maybe_resume_unwind`) on the Rust side of the
//! call, where `evaluate_script` does it. This is what SpiderMonkey's glue does (it returns `false` with no
//! exception pending). The rest of the code that runs after a panic is the caller's: a thread that panicked in
//! script is not in a state to run more script.

use std::cell::RefCell;
use std::collections::HashMap;

use boa_engine::error::PanicError;
use boa_engine::native_function::{NativeFunction, NativeFunctionPointer};
use boa_engine::object::FunctionObjectBuilder;
pub use boa_engine::object::JsObject;
use boa_engine::object::late::{self, LateObject, LateProperties};
use boa_engine::property::{PropertyDescriptor, PropertyKey};
use boa_engine::realm::Realm;
pub use boa_engine::{Context, JsResult, JsString, JsValue};
use boa_engine::{JsNativeError, JsSymbol};
use boa_gc::{Finalize, Gc, Trace};

use super::handed::check_in_current_world;
use super::late_interfaces::is_defined;
use super::proxy::LengthAttribute;
use super::reflector::DomObject;
use super::world::{
    ContextAccess, set_world_interface_object, set_world_length_attribute, set_world_prototype,
    set_world_unforgeable_holder, world_array_method,
};
use super::wrap::wrap_object;
use crate::boa::context::{JSContext, in_native_function, native_functions_running};
use crate::boa::gc::{Handle, HandleObject, HandleValue, Heap};
use crate::boa::interop::{object_to_pointer, pointer_to_object};
use crate::boa::jsapi::JSObject;
use crate::boa::jsval::{JSVal, UndefinedValue};
use crate::boa::panic::{panic_is_pending, pending_panic_message, wrap_panic};
use crate::boa::script::runtime::limits::NATIVE_DEPTH_LIMIT;
use crate::boa::value::{from_jsval, set_pending, set_pending_type_error, to_jsval};

/// A native function of Boa: what the generator writes for each getter, setter and operation.
pub type NativeFn = NativeFunctionPointer;

/// A condition: a function pointer that is given the context, the object that the member (or the interface) is
/// defined on, and the global of the realm, and says whether it is defined there. `Condition::Func` of the
/// generated glue takes the same two handles.
pub type Condition = fn(&mut JSContext, HandleObject, HandleObject) -> bool;

/// The attributes of the property that a member makes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Attributes {
    /// Whether the property is in `for…in` and `Object.keys`.
    pub enumerable: bool,
    /// Whether the property can be deleted or redefined.
    pub configurable: bool,
    /// Whether a data property can be assigned to. An accessor ignores it.
    pub writable: bool,
}

impl Attributes {
    /// An operation of an interface: `{ writable: true, enumerable: true, configurable: true }`.
    pub const OPERATION: Attributes = Attributes {
        enumerable: true,
        configurable: true,
        writable: true,
    };

    /// An attribute of an interface: `{ enumerable: true, configurable: true }`.
    pub const ATTRIBUTE: Attributes = Attributes {
        enumerable: true,
        configurable: true,
        writable: false,
    };

    /// An operation that is `[LegacyUnforgeable]`: `{ writable: false, enumerable: true, configurable: false }`
    /// (SpiderMonkey's `JSPROP_ENUMERATE | JSPROP_PERMANENT | JSPROP_READONLY`).
    pub const UNFORGEABLE_OPERATION: Attributes = Attributes {
        enumerable: true,
        configurable: false,
        writable: false,
    };

    /// An attribute that is `[LegacyUnforgeable]`: `{ enumerable: true, configurable: false }`.
    pub const UNFORGEABLE_ATTRIBUTE: Attributes = Attributes {
        enumerable: true,
        configurable: false,
        writable: false,
    };

    /// A plain data property, as `[Replaceable]` makes one and as `toJSON` makes each of its own: `{ writable:
    /// true, enumerable: true, configurable: true }`.
    pub const DATA: Attributes = Attributes {
        enumerable: true,
        configurable: true,
        writable: true,
    };

    /// An operation that is not enumerable: `{ writable: true, enumerable: false, configurable: true }`, which is
    /// what `[Symbol.iterator]` of an interface is (SpiderMonkey's flags `0`).
    pub const HIDDEN_OPERATION: Attributes = Attributes {
        enumerable: false,
        configurable: true,
        writable: true,
    };
}

/// The name that a [`Member`] has for `[Symbol.iterator]`: `@@iterator`, as WebIDL writes the well-known symbol (a
/// name of an operation is an identifier, so it cannot be mistaken for one).
pub const ITERATOR_NAME: &str = "@@iterator";

/// `prefix` and `name` of a table as one string, the same one for every realm of the thread. A page has many
/// realms and each has all the members of all its interfaces; a string for each took tens of MiB (issue 2459).
/// Both parts are from the generated tables, so there is a bounded number of them.
fn shared_name(prefix: &'static str, name: &'static str) -> JsString {
    thread_local! {
        static NAMES: RefCell<HashMap<(&'static str, &'static str), JsString>> = RefCell::default();
    }
    NAMES.with_borrow_mut(|names| {
        names
            .entry((prefix, name))
            .or_insert_with(|| JsString::from(format!("{prefix}{name}").as_str()))
            .clone()
    })
}

/// The key of the property that a member is: its name, or `Symbol.iterator` for [`ITERATOR_NAME`].
fn member_key(name: &'static str) -> PropertyKey {
    if name == ITERATOR_NAME {
        PropertyKey::from(JsSymbol::iterator())
    } else {
        PropertyKey::from(shared_name("", name))
    }
}

/// What a member is made of.
#[derive(Clone, Copy)]
pub enum Function {
    /// An operation: a function property.
    Method(NativeFn),
    /// Another name of an operation that is in the table before this row: the same function object, as WebIDL's
    /// `[Alias]` makes it (`entries` of a pair iterable or a maplike is also `[Symbol.iterator]`, and `values` of a
    /// setlike is). A row whose target was not defined (its condition said no) defines nothing.
    Alias(&'static str),
    /// A function that `%Array.prototype%` has: the object itself, not a copy, as WebIDL says of `keys`, `values`,
    /// `entries`, `forEach` and `[Symbol.iterator]` (which is `values`) of an interface that has a value iterable or
    /// an indexed getter. The name is the property of `%Array.prototype%` of the realm.
    ArrayMethod(&'static str),
    /// An attribute: an accessor property. A readonly attribute has no setter.
    Accessor {
        /// The getter, named `get <name>`, of length 0.
        getter: NativeFn,
        /// The setter, named `set <name>`, of length 1.
        setter: Option<NativeFn>,
    },
}

/// One row of an interface's table: a property of its prototype object (or of its interface object, for a
/// static member).
#[derive(Clone, Copy)]
pub struct Member {
    /// The name of the property, which is the name of the operation or attribute.
    pub name: &'static str,
    /// The `length` of an operation's function: the number of required arguments. Not used by an accessor.
    pub length: u32,
    /// The function or functions.
    pub function: Function,
    /// The attributes of the property.
    pub attributes: Attributes,
    /// Whether the member is defined in a realm: `None` for always.
    pub condition: Option<Condition>,
}

fn function_object(realm: &Realm, name: JsString, length: usize, function: NativeFn) -> JsObject {
    FunctionObjectBuilder::new(realm, NativeFunction::from_fn_ptr(function))
        .name(name)
        .length(length)
        .build()
        .into()
}

/// The getter or setter of an attribute. Where the attribute is a property of the global object, a name alone
/// reaches it, and it is then called on that object and not on the realm's `this`, the window proxy (our fork's
/// `takes_global_object`): a page that was left reads its own window so, and not the one that the proxy has
/// moved on to. What a member gives to script goes through `outer_object`, so script gets no global object.
fn accessor_object(realm: &Realm, name: JsString, length: usize, function: NativeFn) -> JsObject {
    FunctionObjectBuilder::new(realm, NativeFunction::from_fn_ptr(function))
        .name(name)
        .length(length)
        .takes_global_object()
        .build()
        .into()
}

/// Whether `condition` (if there is one) holds for `object`, in `global`'s realm. The two objects are rooted for
/// the call: a condition runs the embedder's code, which can collect.
fn condition_holds(
    cx: &mut JSContext,
    condition: Option<Condition>,
    object: &JsObject,
    global: &JsObject,
) -> bool {
    let Some(condition) = condition else {
        return true;
    };
    let object = object_to_pointer(cx, object);
    let global = object_to_pointer(cx, global);
    // SAFETY: the pointer is only the key of the roots below, which are made and dropped here, in this order.
    let raw_cx = unsafe { cx.raw_cx_no_gc() };
    crate::rooted!(in(raw_cx) let object = object);
    crate::rooted!(in(raw_cx) let global = global);
    condition(cx, object.handle(), global.handle())
}

/// Defines `members` on `object`, in the order of the table, skipping each whose condition says no. `global` is
/// the global object of the realm, which the conditions are given.
///
/// # Panics
/// If `object` is not an ordinary object that can have these properties defined (a frozen object, say).
pub fn define_members(
    cx: &mut JSContext,
    object: &JsObject,
    global: &JsObject,
    members: &[Member],
) {
    let realm = cx.boa_context().realm().clone();
    for member in members {
        if !condition_holds(cx, member.condition, object, global) {
            continue;
        }
        let context = cx.boa_context();
        let array_method = match member.function {
            Function::ArrayMethod(name) => Some(array_method(context, name)),
            _ => None,
        };
        let descriptor = descriptor_of(&realm, member, array_method, |key| {
            object.borrow().properties().get(key)
        });
        if let Some(descriptor) = descriptor {
            object
                .define_property_or_throw(member_key(member.name), descriptor, context)
                .expect("a member is defined on an ordinary object");
        }
    }
}

/// The function `name` of the `%Array.prototype%` of the current realm, as it was when the realm became a world.
fn array_method(context: &mut Context, name: &'static str) -> JsValue {
    if let Some(function) = world_array_method(context, name) {
        return function;
    }
    let array_prototype = context.intrinsics().constructors().array().prototype();
    let function = array_prototype
        .get(PropertyKey::from(shared_name("", name)), context)
        .expect("`%Array.prototype%` has its methods");
    assert!(
        function.is_callable(),
        "`%Array.prototype%` has a function {name}"
    );
    function
}

/// The property that `member` is, with function objects of `realm`; `None` for an alias of a member that the
/// object does not have. `array_method` is the function of a [`Function::ArrayMethod`] row, and `earlier` gives
/// a property that the object has already. No script runs: its members are data properties and accessors.
fn descriptor_of(
    realm: &Realm,
    member: &Member,
    array_method: Option<JsValue>,
    earlier: impl FnOnce(&PropertyKey) -> Option<PropertyDescriptor>,
) -> Option<PropertyDescriptor> {
    let attributes = member.attributes;
    let data = |value: JsValue| {
        PropertyDescriptor::builder()
            .value(value)
            .writable(attributes.writable)
            .enumerable(attributes.enumerable)
            .configurable(attributes.configurable)
            .build()
    };
    Some(match member.function {
        Function::Method(function) => data(
            function_object(
                realm,
                shared_name("", member.name),
                member.length as usize,
                function,
            )
            .into(),
        ),
        Function::Alias(target) => {
            // The function object that the earlier row made: an own property of the object.
            let target = earlier(&PropertyKey::from(shared_name("", target)))?;
            data(
                target
                    .value()
                    .expect("an operation is a data property")
                    .clone(),
            )
        },
        Function::ArrayMethod(_) => data(array_method.expect("the caller has read it")),
        Function::Accessor { getter, setter } => {
            let getter = accessor_object(realm, shared_name("get ", member.name), 0, getter);
            let setter = setter
                .map(|setter| accessor_object(realm, shared_name("set ", member.name), 1, setter));
            PropertyDescriptor::builder()
                .get(getter)
                // `undefined` if there is none, as WebIDL has it, not no field.
                .set(setter.map_or(JsValue::undefined(), Into::into))
                .enumerable(attributes.enumerable)
                .configurable(attributes.configurable)
                .build()
        },
    })
}

/// The members of a prototype object whose function objects are not made yet (issue 2485). Which members the
/// realm has, and what `%Array.prototype%` had for them, was decided when the realm got the interface.
#[derive(Trace, Finalize)]
struct LateMembers {
    realm: Realm,
    #[unsafe_ignore_trace]
    members: &'static [Member],
    /// The rows of `members` whose condition said no, in order.
    #[unsafe_ignore_trace]
    skipped: Box<[usize]>,
    /// The functions of the [`Function::ArrayMethod`] rows that are not skipped, in order.
    array_methods: Box<[JsValue]>,
    /// The attribute `length`, if it is one of the members: it gets its getter when they are made.
    length: Option<Gc<LengthAttribute>>,
}

impl LateMembers {
    /// Asks what `define_members` of `object` would ask now.
    fn new(
        cx: &mut JSContext,
        object: &JsObject,
        global: &JsObject,
        members: &'static [Member],
    ) -> LateMembers {
        let realm = cx.boa_context().realm().clone();
        let mut skipped = Vec::new();
        let mut array_methods = Vec::new();
        let mut length = None;
        for (row, member) in members.iter().enumerate() {
            if !condition_holds(cx, member.condition, object, global) {
                skipped.push(row);
            } else if let Function::ArrayMethod(name) = member.function {
                array_methods.push(array_method(cx.boa_context(), name));
            } else if is_length_attribute(member) {
                length = Some(LengthAttribute::not_made(object));
            }
        }
        LateMembers {
            realm,
            members,
            skipped: skipped.into(),
            array_methods: array_methods.into(),
            length,
        }
    }
}

fn is_length_attribute(member: &Member) -> bool {
    member.name == "length" && matches!(member.function, Function::Accessor { .. })
}

impl LateProperties for LateMembers {
    fn make(&self, object: &LateObject<'_>) {
        let mut skipped = self.skipped.iter().peekable();
        let mut array_methods = self.array_methods.iter();
        for (row, member) in self.members.iter().enumerate() {
            if skipped.next_if_eq(&&row).is_some() {
                continue;
            }
            let array_method = match member.function {
                Function::ArrayMethod(_) => array_methods.next().cloned(),
                _ => None,
            };
            let descriptor =
                descriptor_of(&self.realm, member, array_method, |key| object.get(key));
            if let Some(descriptor) = descriptor {
                if let Some(length) = &self.length &&
                    is_length_attribute(member) &&
                    let Some(getter) = descriptor.get().and_then(JsValue::as_object)
                {
                    length.made(getter);
                }
                object.add(member_key(member.name), descriptor);
            }
        }
    }
}

/// The prototype object of an interface in the current realm: an ordinary object whose prototype is `parent`
/// (`Object.prototype` if there is none) and which has `members`.
pub fn prototype_object(
    cx: &mut JSContext,
    global: &JsObject,
    parent: Option<&JsObject>,
    members: &[Member],
) -> JsObject {
    let object = JsObject::with_object_proto(cx.boa_context().intrinsics());
    if let Some(parent) = parent {
        assert!(
            object.set_prototype(Some(parent.clone())),
            "a new object can have its prototype set"
        );
    }
    define_members(cx, &object, global, members);
    object
}

/// The holder of an interface's `[LegacyUnforgeable]` members in the current realm: an ordinary object with no
/// prototype that has `members` as own properties, defined in the order of the table, skipping each whose condition
/// says no (SpiderMonkey's `InitLegacyUnforgeablePropertiesOnHolder`). It is registered as the world's holder for
/// `prototype_id`, and every wrapper of the interface that is made in this world after it has the properties
/// copied from it (`wrap`). So the realm has one set of getter and setter objects for the interface, and a wrapper
/// pays for its property storage only.
///
/// Call it with the rest of the interface's objects (`create_interface`), before a wrapper of the interface can
/// exist. `cx` must be in the realm of `global`, which must be a world (`install_world`).
///
/// # Panics
/// If the realm is not a world.
pub fn create_unforgeable_holder(
    cx: &mut JSContext,
    global: &JsObject,
    prototype_id: u16,
    members: &[Member],
) -> JsObject {
    let holder = JsObject::with_null_proto();
    define_members(cx, &holder, global, members);
    set_world_unforgeable_holder(cx, prototype_id, &holder);
    holder
}

// --- The small members (issue 13) -------------------------------------------------------------

/// Defines the data property `name` of `object` with `value` and `attributes`, as `[[DefineOwnProperty]]` of the
/// object would (so a proxy's trap, or an object that cannot take the property, is an exception). Returns false,
/// with the exception pending, if it throws.
fn define_data(
    cx: &mut JSContext,
    object: &JsObject,
    name: &str,
    value: JsValue,
    attributes: Attributes,
) -> bool {
    let descriptor = PropertyDescriptor::builder()
        .value(value)
        .writable(attributes.writable)
        .enumerable(attributes.enumerable)
        .configurable(attributes.configurable)
        .build();
    match object.define_property_or_throw(
        PropertyKey::from(JsString::from(name)),
        descriptor,
        cx.boa_context(),
    ) {
        Ok(_) => true,
        Err(error) => {
            set_pending(cx, error);
            false
        },
    }
}

/// The setter of an attribute with `[PutForwards=forwarded]` (SpiderMonkey's `CGSpecializedForwardingSetter`):
/// reads `attribute` of the object that `this` is the wrapper of, which must be an object, and sets `forwarded` of
/// that object to `value`. Returns false, with the exception pending, if reading or setting throws, or if what was
/// read is not an object (a `TypeError`).
pub fn forward_put<T: DomObject>(
    cx: &mut JSContext,
    this: &T,
    attribute: &str,
    forwarded: &str,
    value: HandleValue<'_>,
) -> bool {
    let object = wrap_object(this, cx);
    let read = object.get(
        PropertyKey::from(JsString::from(attribute)),
        cx.boa_context(),
    );
    let target = match read {
        Ok(target) => target,
        Err(error) => {
            set_pending(cx, error);
            return false;
        },
    };
    let Some(target) = target.as_object() else {
        set_pending_type_error(cx, &format!("Value.{attribute} is not an object."));
        return false;
    };
    let written = target.set(
        PropertyKey::from(JsString::from(forwarded)),
        value_of(value),
        true,
        cx.boa_context(),
    );
    match written {
        Ok(_) => true,
        Err(error) => {
            set_pending(cx, error);
            false
        },
    }
}

/// The setter of an attribute with `[Replaceable]` (SpiderMonkey's `CGSpecializedReplaceableSetter`): defines
/// `name` on the wrapper of `this` as a data property that script can write, enumerate and delete, with `value`.
/// It stands in the place of the accessor of the prototype, which the wrapper's own property hides from then on.
/// Returns false, with the exception pending, if the wrapper cannot take the property.
pub fn replace_property<T: DomObject>(
    cx: &mut JSContext,
    this: &T,
    name: &str,
    value: HandleValue<'_>,
) -> bool {
    let object = wrap_object(this, cx);
    define_data(cx, &object, name, value_of(value), Attributes::DATA)
}

/// A new object like `{}` in the current realm, for `toJSON` to put the attributes of an interface on. The
/// pointer keeps nothing alive: root it before anything else can allocate.
pub fn json_object(cx: &mut JSContext) -> *mut JSObject {
    let object = JsObject::with_object_proto(cx.boa_context().intrinsics());
    object_to_pointer(cx, &object)
}

/// Defines `name` of `result`, the object that `toJSON` makes, as the value of an attribute of the interface:
/// SpiderMonkey's `JS_DefineProperty(.., ENUMERABLE | WRITABLE | CONFIGURABLE)`. Returns false, with the
/// exception pending, if it throws.
pub fn define_json_attribute(
    cx: &mut JSContext,
    result: HandleObject<'_>,
    name: &str,
    value: HandleValue<'_>,
) -> bool {
    let pointer = std::ptr::NonNull::new(result.get()).expect("the result of toJSON is not null");
    // SAFETY: the handle holds an object that something keeps alive.
    let result = unsafe { pointer_to_object(pointer) };
    define_data(cx, &result, name, value_of(value), Attributes::DATA)
}

/// `Symbol.unscopables` of the prototype object of an interface whose members `names` have `[Unscopable]`
/// (SpiderMonkey's `create_unscopable_object`): an object with no prototype that has each name as a property
/// whose value is `true`, which `with` statements ask. The property is not writable and not enumerable, and can
/// be configured, as WebIDL says. Nothing is done for no names.
pub fn define_unscopables(cx: &mut JSContext, objects: &InterfaceObjects, names: &[&str]) {
    if names.is_empty() {
        return;
    }
    let unscopables = JsObject::with_null_proto();
    for name in names {
        assert!(
            define_data(
                cx,
                &unscopables,
                name,
                JsValue::from(true),
                Attributes::DATA
            ),
            "a name is defined on a new object"
        );
    }
    let descriptor = PropertyDescriptor::builder()
        .value(unscopables)
        .writable(false)
        .enumerable(false)
        .configurable(true)
        .build();
    objects
        .prototype
        .define_property_or_throw(
            PropertyKey::from(JsSymbol::unscopables()),
            descriptor,
            cx.boa_context(),
        )
        .expect("Symbol.unscopables is defined on a new object");
}

/// The names of `[LegacyWindowAlias]` (`SVGMatrix` for `DOMMatrix`): each is another property of the global that
/// has the interface object of the interface. The generated glue calls it for a global that a window is exposed
/// on only (SpiderMonkey's `create_noncallback_interface_object` asks `is_exposed_in(global, WINDOW)`). Nothing
/// is done for an interface that has no interface object.
pub fn define_legacy_window_aliases(
    cx: &mut JSContext,
    global: &JsObject,
    objects: &InterfaceObjects,
    aliases: &[&str],
) {
    let Some(interface) = &objects.interface else {
        return;
    };
    for alias in aliases {
        define_on_global(cx, global, alias, interface);
    }
}

// --- Constants, names and the other properties of the objects of an interface -----------------

/// The value of a WebIDL constant.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ConstantValue {
    /// `long`, `short` and the like.
    Int(i32),
    /// `unsigned long`, `unsigned short` and the like.
    Uint(u32),
    /// `double` and `float`.
    Double(f64),
    /// `boolean`.
    Bool(bool),
    /// `null`.
    Null,
}

impl ConstantValue {
    fn to_value(self) -> JsValue {
        match self {
            ConstantValue::Int(value) => JsValue::from(value),
            ConstantValue::Uint(value) => JsValue::from(value),
            ConstantValue::Double(value) => JsValue::from(value),
            ConstantValue::Bool(value) => JsValue::from(value),
            ConstantValue::Null => JsValue::null(),
        }
    }
}

/// A WebIDL constant: a property that is enumerable, not writable and not configurable.
#[derive(Clone, Copy, Debug)]
pub struct Constant {
    /// The name of the property.
    pub name: &'static str,
    /// Its value.
    pub value: ConstantValue,
}

/// Constants that are defined together, under one condition (SpiderMonkey's `Guard<&[ConstantSpec]>`).
#[derive(Clone, Copy)]
pub struct ConstantGroup {
    /// Whether the constants are defined in the realm: `None` for always.
    pub condition: Option<Condition>,
    /// The constants.
    pub constants: &'static [Constant],
}

/// Defines the constants of `groups` on `object`, in order, skipping the group whose condition says no.
///
/// # Panics
/// If `object` already has one of them and it cannot be redefined.
pub fn define_constants(
    cx: &mut JSContext,
    object: &JsObject,
    global: &JsObject,
    groups: &[ConstantGroup],
) {
    for group in groups {
        if !condition_holds(cx, group.condition, object, global) {
            continue;
        }
        for constant in group.constants {
            let descriptor = PropertyDescriptor::builder()
                .value(constant.value.to_value())
                .writable(false)
                .enumerable(true)
                .configurable(false)
                .build();
            object
                .define_property_or_throw(
                    PropertyKey::from(shared_name("", constant.name)),
                    descriptor,
                    cx.boa_context(),
                )
                .expect("a constant is defined on an ordinary object");
        }
    }
}

/// Defines the data property `name` of `object`, with `value` and `attributes`.
///
/// # Panics
/// If `object` has the property already and it cannot be redefined.
pub fn define_value(
    cx: &mut impl ContextAccess,
    object: &JsObject,
    name: &str,
    value: impl Into<JsValue>,
    attributes: Attributes,
) {
    let descriptor = PropertyDescriptor::builder()
        .value(value)
        .writable(attributes.writable)
        .enumerable(attributes.enumerable)
        .configurable(attributes.configurable)
        .build();
    object
        .define_property_or_throw(
            PropertyKey::from(JsString::from(name)),
            descriptor,
            cx.boa_context(),
        )
        .expect("the property can be defined on an ordinary object");
}

/// A property that is neither writable, nor enumerable, nor configurable: `prototype` of an interface object.
const FIXED: Attributes = Attributes {
    enumerable: false,
    configurable: false,
    writable: false,
};

/// A property that can be changed and deleted and is not enumerable: a name on the global, `constructor`.
const HIDDEN: Attributes = Attributes {
    enumerable: false,
    configurable: true,
    writable: true,
};

/// A property that is only configurable: `name`, `length` and `Symbol.toStringTag`.
const CONFIGURABLE_ONLY: Attributes = Attributes {
    enumerable: false,
    configurable: true,
    writable: false,
};

/// Defines `Symbol.toStringTag` of `object`: `name`, not writable, not enumerable, configurable.
pub(crate) fn define_to_string_tag(cx: &mut JSContext, object: &JsObject, name: &str) {
    let descriptor = PropertyDescriptor::builder()
        .value(JsString::from(name))
        .writable(CONFIGURABLE_ONLY.writable)
        .enumerable(CONFIGURABLE_ONLY.enumerable)
        .configurable(CONFIGURABLE_ONLY.configurable)
        .build();
    object
        .define_property_or_throw(
            PropertyKey::from(JsSymbol::to_string_tag()),
            descriptor,
            cx.boa_context(),
        )
        .expect("toStringTag can be defined on an ordinary object");
}

/// Defines `object` as the property `name` of the global: what script finds an interface by. Writable,
/// configurable, not enumerable, as SpiderMonkey's `define_on_global_object` and WebIDL say. A name that was still
/// waiting (`js::dom::defer_interfaces`) is not any more.
pub fn define_on_global(cx: &mut JSContext, global: &JsObject, name: &str, object: &JsObject) {
    is_defined(cx, name);
    define_value(cx, global, name, object.clone(), HIDDEN);
}

/// The function that is the body of an interface object that has no constructor: it throws `TypeError`, called or
/// constructed (`InterfaceConstructorBehavior::throw()` of SpiderMonkey's `interface.rs`).
fn illegal_constructor(_: &JsValue, _: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    Err(JsNativeError::typ()
        .with_message("Illegal constructor.")
        .into())
}

/// An interface object, which is not defined anywhere yet: a function that is a constructor, with `name` and
/// `length`; its prototype is `parent` (the interface object of the parent interface) or `Function.prototype`.
/// `constructor` is the function that `new` calls (`this` is `new.target`), or `None` for one that throws.
pub fn interface_object(
    cx: &mut JSContext,
    name: &str,
    length: u32,
    parent: Option<&JsObject>,
    constructor: Option<NativeFn>,
) -> JsObject {
    let realm = cx.boa_context().realm().clone();
    let function = constructor.unwrap_or(illegal_constructor);
    let object: JsObject =
        FunctionObjectBuilder::new(&realm, NativeFunction::from_fn_ptr(function))
            .name(JsString::from(name))
            .length(length as usize)
            .constructor(true)
            .build()
            .into();
    if let Some(parent) = parent {
        assert!(
            object.set_prototype(Some(parent.clone())),
            "a new function can have its prototype set"
        );
    }
    object
}

/// `JS_LinkConstructorAndPrototype`: `interface.prototype` is `prototype` (not writable, not enumerable, not
/// configurable) and `prototype.constructor` is `interface` (writable, configurable, not enumerable).
pub fn link_constructor_and_prototype(
    cx: &mut JSContext,
    interface: &JsObject,
    prototype: &JsObject,
) {
    define_value(cx, interface, "prototype", prototype.clone(), FIXED);
    define_value(cx, prototype, "constructor", interface.clone(), HIDDEN);
}

// --- An interface -----------------------------------------------------------------------------

/// What a prototype object that has no parent interface inherits from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrototypeBase {
    /// `%Object.prototype%`: every interface that has no parent.
    Object,
    /// `%Error.prototype%`: an interface with `[ExceptionClass]` (`DOMException`). An interface that
    /// inherits from one says so too: the objects of both are errors to `Error.isError`.
    Error,
    /// `%IteratorPrototype%`: the prototype object of an iterator interface (`Headers Iterator`), which has
    /// `Symbol.iterator` returning `this`, so that an iterator is itself iterable (SpiderMonkey's
    /// `InitType::RealmIteratorPrototype`).
    Iterator,
}

/// What an interface needs to be made in a realm. The generator writes it from the descriptor (the member tables
/// are `BindingTables::<D>::MEMBERS` and the other two); the prototypes of the parent are objects that were made
/// before (`GetProtoObject` of the parent makes it if it was not).
pub struct InterfaceSpec<'a> {
    /// The interface's name: the `name` of its interface object and its `Symbol.toStringTag`.
    pub name: &'static str,
    /// Its prototype id, with which the world finds the prototype (`wrap`, `GetProtoObject`).
    pub prototype_id: u16,
    /// Its constructor id, with which the world finds the interface object (`GetConstructorObject`); `None` for
    /// an interface whose interface object the world does not keep (one that nothing extends).
    pub constructor_id: Option<u16>,
    /// The prototype object of the parent interface; `base` decides when there is none.
    pub parent_prototype: Option<&'a JsObject>,
    /// What the prototype object inherits from when there is no parent interface.
    pub base: PrototypeBase,
    /// The interface object of the parent interface; `Function.prototype` if there is none.
    pub parent_interface: Option<&'a JsObject>,
    /// The operations and attributes of the prototype object.
    pub members: &'static [Member],
    /// The static operations and attributes of the interface object.
    pub static_members: &'a [Member],
    /// The constants, defined on the prototype object and on the interface object.
    pub constants: &'a [ConstantGroup],
    /// Whether the interface has an interface object (no `[LegacyNoInterfaceObject]`). If it has not, only the
    /// prototype object is made, and nothing is defined on the global.
    pub has_interface_object: bool,
    /// The `length` of the interface object: the number of required arguments of the constructor.
    pub length: u32,
    /// The function `new` calls, or `None` for an interface object that throws `TypeError` (issue 11).
    pub constructor: Option<NativeFn>,
    /// The factory functions of the interface (`[LegacyFactoryFunction=Image(…)]`): functions that are defined
    /// on the global, which `new` calls as it calls `constructor`, and whose `prototype` is this interface's
    /// prototype object.
    pub factory_functions: &'a [FactoryFunction],
}

/// A `[LegacyFactoryFunction]` of an interface: `new Image(width, height)`, a constructor of the global by a name
/// that is not the interface's (`HTMLImageElement`, `HTMLOptionElement` and `HTMLAudioElement` have one).
#[derive(Clone, Copy)]
pub struct FactoryFunction {
    /// The name of the function and of the property of the global.
    pub name: &'static str,
    /// The number of its required arguments.
    pub length: u32,
    /// What `new` calls: `this` is `new.target`, as for the interface object's constructor.
    pub function: NativeFn,
}

/// The objects that [`create_interface`] made.
pub struct InterfaceObjects {
    /// The prototype object.
    pub prototype: JsObject,
    /// The interface object, if the interface has one.
    pub interface: Option<JsObject>,
}

/// Makes the prototype object and the interface object of an interface in the current realm, as WebIDL says:
///
/// - the prototype object has the members, `constructor`, `Symbol.toStringTag` and the constants, and is
///   registered as the world's prototype of the interface (so that `wrap` finds it);
/// - the interface object is a function with `name`, `length`, `prototype`, the static members and the
///   constants, whose prototype is the parent's interface object, and is the world's interface object;
/// - the interface object is defined on `global`.
///
/// `cx` must be in the realm of `global`, and the realm must be a world (`install_world`).
///
/// # Panics
/// If the realm is not a world.
pub fn create_interface(
    cx: &mut JSContext,
    global: &JsObject,
    spec: &InterfaceSpec<'_>,
) -> InterfaceObjects {
    make_interface(cx, global, spec, true)
}

/// [`create_interface`] for an interface with `[LegacyNamespace]`: the interface object is not defined on `global`,
/// where a script can have a variable of this name by now. `js::wasm::define_in_namespace` defines it.
///
/// # Panics
/// If the realm is not a world.
pub fn create_interface_in_namespace(
    cx: &mut JSContext,
    global: &JsObject,
    spec: &InterfaceSpec<'_>,
) -> InterfaceObjects {
    make_interface(cx, global, spec, false)
}

fn make_interface(
    cx: &mut JSContext,
    global: &JsObject,
    spec: &InterfaceSpec<'_>,
    on_global: bool,
) -> InterfaceObjects {
    if spec.base == PrototypeBase::Error {
        super::wrap::note_error_interface(spec.prototype_id);
    }
    let base = match spec.base {
        PrototypeBase::Object => None,
        PrototypeBase::Error => Some(
            cx.boa_context()
                .intrinsics()
                .constructors()
                .error()
                .prototype(),
        ),
        // `%IteratorPrototype%` is the realm's own intrinsic (`Iterator.prototype`), read from the fork's standard
        // constructors. It is not read through `%ArrayIteratorPrototype%.[[Prototype]]`, which a script can change
        // (`Object.setPrototypeOf`) before the first iterator of the realm is wrapped.
        PrototypeBase::Iterator => Some(
            cx.boa_context()
                .intrinsics()
                .constructors()
                .iterator()
                .prototype(),
        ),
    };
    let parent = spec.parent_prototype.cloned().or(base).unwrap_or_else(|| {
        cx.boa_context()
            .intrinsics()
            .constructors()
            .object()
            .prototype()
    });
    // The members are made when script first asks this object for a property (issue 2485). What the realm gets
    // now is put on it before `late::defer`, which keeps the members in front.
    let prototype = late::object(Some(parent));
    let members =
        (!spec.members.is_empty()).then(|| LateMembers::new(cx, &prototype, global, spec.members));
    define_to_string_tag(cx, &prototype, spec.name);
    define_constants(cx, &prototype, global, spec.constants);
    set_world_prototype(cx, spec.prototype_id, &prototype);

    let interface = spec.has_interface_object.then(|| {
        let interface = interface_object(
            cx,
            spec.name,
            spec.length,
            spec.parent_interface,
            spec.constructor,
        );
        define_members(cx, &interface, global, spec.static_members);
        define_constants(cx, &interface, global, spec.constants);
        link_constructor_and_prototype(cx, &interface, &prototype);
        if let Some(id) = spec.constructor_id {
            set_world_interface_object(cx, id, &interface);
        }
        if on_global {
            define_on_global(cx, global, spec.name, &interface);
        }
        for factory in spec.factory_functions {
            define_factory_function(cx, global, &prototype, factory);
        }
        interface
    });
    // Last: a property defined after this makes the members.
    if let Some(members) = members {
        if let Some(length) = &members.length {
            set_world_length_attribute(cx, spec.prototype_id, length);
        }
        late::defer(&prototype, Box::new(members));
    }
    InterfaceObjects {
        prototype,
        interface,
    }
}

/// A `[LegacyFactoryFunction]`: a function that is a constructor, defined on the global by its own name (writable,
/// configurable, not enumerable), whose `prototype` is the interface's prototype object (not writable, not
/// enumerable, not configurable), so that `new Image().constructor` is `HTMLImageElement`'s interface object, and
/// `Image.prototype === HTMLImageElement.prototype`.
fn define_factory_function(
    cx: &mut JSContext,
    global: &JsObject,
    prototype: &JsObject,
    factory: &FactoryFunction,
) {
    let realm = cx.boa_context().realm().clone();
    let function: JsObject =
        FunctionObjectBuilder::new(&realm, NativeFunction::from_fn_ptr(factory.function))
            .name(JsString::from(factory.name))
            .length(factory.length as usize)
            .constructor(true)
            .build()
            .into();
    define_value(cx, &function, "prototype", prototype.clone(), FIXED);
    define_on_global(cx, global, factory.name, &function);
}

/// `GetPrototypeFromConstructor`'s read: the `prototype` property of `new_target` (the `this` of a native
/// constructor, which is what `new` passes), if it is an object. `Ok(None)` is a `prototype` that is not an object
/// (a class whose `prototype` was changed to a number, say), in which case the caller falls back on the world's
/// prototype of the interface. `Err(())` is an exception that the read threw (a getter that throws, a proxy trap),
/// which is left pending.
///
/// # Errors
/// When the read throws; the exception is pending on `cx`.
#[allow(clippy::result_unit_err)]
pub fn prototype_of_new_target(
    cx: &mut JSContext,
    new_target: &JsValue,
) -> Result<Option<JsObject>, ()> {
    let Some(object) = new_target.as_object() else {
        return Ok(None);
    };
    match object.get(JsString::from("prototype"), cx.boa_context()) {
        Ok(value) => Ok(value.as_object()),
        Err(error) => {
            crate::boa::value::set_pending(cx, error);
            Err(())
        },
    }
}

/// The object of a callback interface that has constants (`NodeFilter`): an ordinary object with the constants
/// and a `name`, defined on `global`, and the world's object for `constructor_id`.
pub fn create_callback_interface_object(
    cx: &mut JSContext,
    global: &JsObject,
    name: &'static str,
    constructor_id: u16,
    constants: &[ConstantGroup],
) -> JsObject {
    let object = JsObject::with_object_proto(cx.boa_context().intrinsics());
    define_constants(cx, &object, global, constants);
    define_value(cx, &object, "name", JsString::from(name), CONFIGURABLE_ONLY);
    set_world_interface_object(cx, constructor_id, &object);
    define_on_global(cx, global, name, &object);
    object
}

/// The object of a namespace: an ordinary object with the static members, the constants and `Symbol.toStringTag`,
/// defined on `global`, and the world's object for `constructor_id`. Its prototype is an empty object of its
/// own, as SpiderMonkey's build makes it and the Console Standard asks of `console`.
pub fn create_namespace_object(
    cx: &mut JSContext,
    global: &JsObject,
    name: &'static str,
    constructor_id: u16,
    members: &[Member],
    constants: &[ConstantGroup],
) -> JsObject {
    let prototype = JsObject::with_object_proto(cx.boa_context().intrinsics());
    let object = prototype_object(cx, global, Some(&prototype), members);
    define_to_string_tag(cx, &object, name);
    define_constants(cx, &object, global, constants);
    set_world_interface_object(cx, constructor_id, &object);
    define_on_global(cx, global, name, &object);
    object
}

/// Runs `body` as the body of a generated native function: with a `JSContext`, under `wrap_panic`, and with the
/// exception that it leaves pending thrown to script when it returns. See the module's documentation for what a
/// panic does.
///
/// # Errors
/// The exception that `body` left pending, or `PanicError` if it panicked; a `RangeError`, without running
/// `body`, if [`NATIVE_DEPTH_LIMIT`] native functions run inside each other already.
pub fn native_call<R>(
    context: &mut Context,
    body: impl FnOnce(&mut JSContext) -> R,
) -> JsResult<R> {
    if native_functions_running() >= NATIVE_DEPTH_LIMIT {
        return Err(JsNativeError::range()
            .with_message("Maximum call stack size exceeded")
            .into());
    }
    let mut body = Some(body);
    let mut out = None;
    let thrown = in_native_function(context, |cx| {
        wrap_panic(&mut || {
            if let Some(body) = body.take() {
                let value = body(cx);
                // Before the value counts: a check that panics is a body that panicked.
                check_what_is_thrown(cx);
                out = Some(value);
            }
        });
    });
    match (thrown, out) {
        (Ok(()), Some(value)) => Ok(value),
        // The body panicked: the payload is on the thread for the caller of the script to resume, and script
        // stops with an error that it cannot catch.
        (_, None) => {
            debug_assert!(
                panic_is_pending(),
                "the body of a native function ended without a value or a panic"
            );
            let message = pending_panic_message().unwrap_or_else(|| "a Rust panic".to_owned());
            Err(PanicError::new(format!(
                "a Rust panic in a native function of the DOM: {message}"
            ))
            .into())
        },
        (Err(error), Some(_)) => Err(error),
    }
}

/// Panics in a debug build if the pending exception is a wrapper or a function of another world (`handed.rs`).
fn check_what_is_thrown(cx: &mut JSContext) {
    if !cfg!(debug_assertions) {
        return;
    }
    let Some(error) = cx.take_pending() else {
        return;
    };
    if let Some(value) = error.as_opaque() {
        check_in_current_world(cx, value, "what a native function throws");
    }
    cx.set_pending(error);
}

/// The arguments of a call, as values that something roots: what the converters of the arguments are given
/// handles to. SpiderMonkey's `args.get(i)` is [`Arguments::get`].
pub struct Arguments {
    slots: Vec<Heap<JSVal>>,
    undefined: Heap<JSVal>,
    argc: usize,
}

impl Arguments {
    /// The first `used` of `args` (or all of them, if there are fewer) as rooted values. Every value has a
    /// `JSVal`, so the result is always `Some`.
    #[must_use]
    pub fn new(cx: &mut JSContext, args: &[JsValue], used: usize) -> Option<Arguments> {
        let undefined = Heap::default();
        undefined.set(UndefinedValue());
        let mut slots = Vec::with_capacity(used.min(args.len()));
        for value in args.iter().take(used) {
            let slot = Heap::default();
            // The value is rooted by the slot before anything else can allocate.
            slot.set(to_jsval(cx, value)?);
            slots.push(slot);
        }
        Some(Arguments {
            slots,
            undefined,
            argc: args.len(),
        })
    }

    /// How many arguments the call had.
    #[must_use]
    pub fn argc(&self) -> usize {
        self.argc
    }

    /// The argument at `index`, or `undefined` if the call had fewer (or if it was not asked for in `new`).
    #[must_use]
    pub fn get(&self, index: usize) -> HandleValue<'_> {
        let slot = self.slots.get(index).unwrap_or(&self.undefined);
        // SAFETY: the slot is alive as long as `self`, and is not moved while the handle is in use (the
        // vector is not changed after `new`).
        unsafe { slot.handle() }
    }
}

/// The value of Boa for a rooted `JSVal`: what a generated native function returns.
#[must_use]
pub fn value_of(value: Handle<'_, JSVal>) -> JsValue {
    // SAFETY: a handle holds a live value.
    unsafe { from_jsval(value.get()) }
}
