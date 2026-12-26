// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Global interfaces and namespaces on Boa (issue 22 of `docs/design/boa-swap/milestone-3.md`, step g): the
//! realm that a global is, the properties that it has as its own, the interface objects that it exposes, and the
//! members of a namespace.
//!
//! The interfaces are the ones of the generator's small set (`codegen/tests/webidls/`): `Window`, with an
//! attribute, an operation, a constant and an unforgeable attribute that are properties of the global object;
//! `TestWorkerGlobalScope`, a second kind of global that is exposed as nothing but itself; and the namespace
//! `console`, which both globals have (`Exposed=*`). As in `small_members.rs`, the generated glue is written by
//! hand **in the text that the generator writes** (the goldens under `codegen/tests/golden/boa/` record it, and
//! the build of the 589 files compiles it), less the `<D>`, and less what the glue asks of the embedder that this
//! build has no use for: `define_all_exposed_interfaces::<D>` is `define_exposed_interfaces` over the table of
//! the interfaces of this file, and the global that a namespace's member is given is the DOM object of the
//! current realm's global object (`D::GlobalScope::from_current_realm`). The `Window` of this build has a parent
//! (`GlobalScope`, which the crate's own code asks for), so the chain of its prototype objects is shorter here
//! than the golden's. What the tests run is the library's own: `create_global_object` (the realm, the world, the
//! global object that is the wrapper of the DOM object), `define_global_properties`, `set_global_prototype`, the
//! definition of the interface objects and `create_namespace_interface_objects`.
//!
//! Every test runs on a thread of its own that ends in order and fails if a DOM object is still alive, with or
//! without `gc-stress`.

#![allow(
    non_snake_case,
    unused_variables,
    clippy::let_unit_value,
    clippy::needless_return,
    clippy::unnecessary_cast
)]

use std::cell::RefCell;
use std::ptr;

use js::context::JSContext;
use js::conversions::{ConversionResult, FromJSValConvertible, ToJSValConvertible};
use js::dom::interface::{
    Attributes, Constant, ConstantGroup, ConstantValue, Context, Function, JsResult, JsValue,
    Member, PrototypeBase,
};
use js::dom::{
    ContextAccess, DomObject, DomRoot, existing_wrapper, unwrap_dom, wrap_object, wrapper_world,
};
use js::error::throw_type_error;
use js::jsapi::JSObject;
use js::realm::AutoRealm;
use js::rooted;
use js::rust::{HandleObject, MutableHandleObject};
use script_bindings::codegen::Globals::Globals;
use script_bindings::codegen::PrototypeList;
use script_bindings::conversions::StringificationBehavior;
use script_bindings::domstring::DOMString;
use script_bindings::interface::{
    InterfaceInit, NamespaceInit, ProtoOrIfaceIndex, create_global_object, create_interface,
    create_namespace_interface_objects, define_dom_interface, define_exposed_interfaces,
    define_global_properties, get_per_interface_object_handle, is_exposed_in, set_global_prototype,
};
use script_bindings::interfaces::Interface;
use script_bindings::utils::{
    generic_getter, generic_method, generic_setter, generic_static_method,
};

use crate::dom::types::{TestWorkerGlobalScope, Window};
use crate::harness::Page;
use crate::with_page;

// --- What the glue calls on the embedder, as a test double -----------------------------------------

thread_local! {
    /// What `Window::SetName` was given last.
    static NAME: RefCell<String> = const { RefCell::new(String::new()) };
    /// What `Window::Note` was given, in order, and what `console.log` and `console.count` were given.
    static NOTES: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    /// The `Window` that the last call of a namespace's member found as its global.
    static SEEN: RefCell<Option<DomRoot<Window>>> = const { RefCell::new(None) };
    /// The windows that a test made: the page's script holds their wrappers, and this holds the DOM objects.
    static WINDOWS: RefCell<Vec<DomRoot<Window>>> = const { RefCell::new(Vec::new()) };
}

impl Window {
    /// `WindowMethods::Window`: the window itself, as the real `window` attribute answers.
    fn Window(&self) -> DomRoot<Window> {
        DomRoot::from_ref(self)
    }

    fn Name(&self) -> DOMString {
        NAME.with(|name| DOMString::from(name.borrow().clone()))
    }

    fn SetName(&self, value: DOMString) {
        NAME.with(|name| *name.borrow_mut() = value.to_string());
    }

    fn Note(&self, text: DOMString) {
        NOTES.with(|notes| notes.borrow_mut().push(text.to_string()));
    }
}

impl TestWorkerGlobalScope {
    fn Label(&self) -> DOMString {
        DOMString::from("worker")
    }
}

/// What a `FromJSValConvertible::from_jsval` of a `DOMString` argument is in the generated glue.
macro_rules! domstring_argument {
    ($cx:ident, $args:ident, $index:expr) => {
        match FromJSValConvertible::from_jsval(
            $cx,
            $args.get($index),
            StringificationBehavior::Default,
        ) {
            Ok(ConversionResult::Success(value)) => value,
            Ok(ConversionResult::Failure(error)) => {
                throw_type_error($cx, error.as_ref());
                return false;
            },
            _ => {
                return false;
            },
        }
    };
}

/// `D::GlobalScope::from_current_realm`: the DOM object of the global of the current realm, which is the realm
/// of the function that is running.
fn the_global(cx: &mut JSContext) -> DomRoot<Window> {
    let global = cx.boa_context().global_object();
    let found = unwrap_dom::<Window>(&global).expect("the global object of the realm is a window");
    SEEN.with(|seen| *seen.borrow_mut() = Some(found.clone()));
    found
}

// --- The glue of `Window` ---------------------------------------------------------------------------

mod window {
    use super::*;

    fn note(this: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
        generic_method::<Window>(this, args, context, 1, |cx, this, args, rval| {
            let argc = args.argc();
            if argc < 1 {
                throw_type_error(cx, c"Not enough arguments to \"Window.note\".");
                return false;
            }
            let arg0: DOMString = domstring_argument!(cx, args, 0);
            let result: () = this.Note(arg0);

            (result).to_jsval(cx, rval);
            return true;
        })
    }

    fn get_name(this: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
        generic_getter::<Window>(this, args, context, |cx, this, rval| {
            let result: DOMString = this.Name();

            (result).to_jsval(cx, rval);
            return true;
        })
    }

    fn set_name(this: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
        generic_setter::<Window>(this, args, context, |cx, this, args| {
            let arg0: DOMString = domstring_argument!(cx, args, 0);
            let result: () = this.SetName(arg0);

            true
        })
    }

    fn get_window(this: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
        generic_getter::<Window>(this, args, context, |cx, this, rval| {
            let result: DomRoot<Window> = this.Window();

            (result).to_jsval(cx, rval);
            return true;
        })
    }

    /// `BindingTables::<D>::MEMBERS`.
    pub(super) const MEMBERS: &[Member] = &[
        Member {
            name: "note",
            length: 1,
            function: Function::Method(note),
            attributes: Attributes::OPERATION,
            condition: None,
        },
        Member {
            name: "name",
            length: 0,
            function: Function::Accessor {
                getter: get_name,
                setter: Some(set_name),
            },
            attributes: Attributes::ATTRIBUTE,
            condition: None,
        },
    ];

    /// `BindingTables::<D>::UNFORGEABLE_MEMBERS`.
    pub(super) const UNFORGEABLE_MEMBERS: &[Member] = &[Member {
        name: "window",
        length: 0,
        function: Function::Accessor {
            getter: get_window,
            setter: None,
        },
        attributes: Attributes::UNFORGEABLE_ATTRIBUTE,
        condition: None,
    }];

    /// `BindingTables::<D>::CONSTANTS`.
    pub(super) const CONSTANTS: &[ConstantGroup] = &[ConstantGroup {
        condition: None,
        constants: &[Constant {
            name: "ANSWER",
            value: ConstantValue::Int(42),
        }],
    }];

    /// What `Wrap` is in the generated text, with the table of this file's interfaces for
    /// `define_all_exposed_interfaces::<D>`.
    pub fn Wrap(
        cx: &mut JSContext,
        origin: &servo_url::MutableOrigin,
        object: Box<Window>,
    ) -> DomRoot<Window> {
        rooted!(&in(cx) let mut obj = ptr::null_mut::<JSObject>());
        let root = create_global_object(cx, object, Globals::WINDOW, obj.handle_mut());
        assert!(!obj.is_null());

        let mut cx = AutoRealm::new_from_handle(cx, obj.handle());
        let cx = &mut cx;

        define_exposed_interfaces(cx, obj.handle(), INTERFACES.iter());

        rooted!(&in(cx) let mut canonical_proto = ptr::null_mut::<JSObject>());
        GetProtoObject(cx, obj.handle(), canonical_proto.handle_mut());
        set_global_prototype(cx, obj.handle(), canonical_proto.handle());

        define_global_properties(cx, obj.handle(), MEMBERS, CONSTANTS, UNFORGEABLE_MEMBERS);

        root
    }

    pub fn GetProtoObject(cx: &mut JSContext, global: HandleObject, rval: MutableHandleObject) {
        get_per_interface_object_handle(
            cx,
            global,
            ProtoOrIfaceIndex::ID(PrototypeList::ID::Window),
            CreateInterfaceObjects,
            rval,
        )
    }

    pub fn DefineDOMInterface(cx: &mut JSContext, global: HandleObject) {
        define_dom_interface(
            cx,
            global,
            ProtoOrIfaceIndex::ID(PrototypeList::ID::Window),
            CreateInterfaceObjects,
            ConstructorEnabled,
        )
    }

    pub fn ConstructorEnabled(cx: &mut JSContext, aObj: HandleObject) -> bool {
        is_exposed_in(cx, aObj, Globals::WINDOW)
    }

    fn CreateInterfaceObjects(cx: &mut JSContext, global: HandleObject) {
        create_interface(
            cx,
            global,
            InterfaceInit {
                name: "Window",
                base: PrototypeBase::Object,
                parent_prototype: None,
                parent_interface: None,
                prototype_id: PrototypeList::ID::Window,
                constructor_id: None,
                has_interface_object: true,
                length: 0,
                constructor: None,
                factory_functions: &[],
                members: &[],
                static_members: &[],
                constants: CONSTANTS,
            },
        );
    }
}

// --- The glue of `TestWorkerGlobalScope` --------------------------------------------------------------

pub(crate) mod worker {
    use super::*;

    fn get_label(this: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
        generic_getter::<TestWorkerGlobalScope>(this, args, context, |cx, this, rval| {
            let result: DOMString = this.Label();

            (result).to_jsval(cx, rval);
            return true;
        })
    }

    /// `BindingTables::<D>::MEMBERS`.
    pub(super) const MEMBERS: &[Member] = &[Member {
        name: "label",
        length: 0,
        function: Function::Accessor {
            getter: get_label,
            setter: None,
        },
        attributes: Attributes::ATTRIBUTE,
        condition: None,
    }];

    pub fn Wrap(
        cx: &mut JSContext,
        origin: &servo_url::MutableOrigin,
        object: Box<TestWorkerGlobalScope>,
    ) -> DomRoot<TestWorkerGlobalScope> {
        rooted!(&in(cx) let mut obj = ptr::null_mut::<JSObject>());
        let root = create_global_object(
            cx,
            object,
            Globals::TEST_WORKER_GLOBAL_SCOPE,
            obj.handle_mut(),
        );
        assert!(!obj.is_null());

        let mut cx = AutoRealm::new_from_handle(cx, obj.handle());
        let cx = &mut cx;

        define_exposed_interfaces(cx, obj.handle(), INTERFACES.iter());

        rooted!(&in(cx) let mut canonical_proto = ptr::null_mut::<JSObject>());
        GetProtoObject(cx, obj.handle(), canonical_proto.handle_mut());
        set_global_prototype(cx, obj.handle(), canonical_proto.handle());

        define_global_properties(cx, obj.handle(), MEMBERS, &[], &[]);

        root
    }

    pub fn GetProtoObject(cx: &mut JSContext, global: HandleObject, rval: MutableHandleObject) {
        get_per_interface_object_handle(
            cx,
            global,
            ProtoOrIfaceIndex::ID(PrototypeList::ID::TestWorkerGlobalScope),
            CreateInterfaceObjects,
            rval,
        )
    }

    pub fn DefineDOMInterface(cx: &mut JSContext, global: HandleObject) {
        define_dom_interface(
            cx,
            global,
            ProtoOrIfaceIndex::ID(PrototypeList::ID::TestWorkerGlobalScope),
            CreateInterfaceObjects,
            ConstructorEnabled,
        )
    }

    pub fn ConstructorEnabled(cx: &mut JSContext, aObj: HandleObject) -> bool {
        is_exposed_in(cx, aObj, Globals::TEST_WORKER_GLOBAL_SCOPE)
    }

    fn CreateInterfaceObjects(cx: &mut JSContext, global: HandleObject) {
        create_interface(
            cx,
            global,
            InterfaceInit {
                name: "TestWorkerGlobalScope",
                base: PrototypeBase::Object,
                parent_prototype: None,
                parent_interface: None,
                prototype_id: PrototypeList::ID::TestWorkerGlobalScope,
                constructor_id: None,
                has_interface_object: true,
                length: 0,
                constructor: None,
                factory_functions: &[],
                members: &[],
                static_members: &[],
                constants: &[],
            },
        );
    }
}

// --- The glue of the namespace `console` --------------------------------------------------------------

mod console {
    use super::*;

    fn log(this: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
        generic_static_method(this, args, context, args.len(), |cx, args, rval| {
            let global = the_global(cx);
            let argc = args.argc();
            let mut arg0 = vec![];
            if argc > 0 {
                arg0.reserve(argc as usize);
                for variadicArg in 0..argc {
                    let slot: js::rust::HandleValue = args.get(variadicArg);
                    arg0.push(slot);
                }
            }
            let result: () = Console_Log(&global, arg0);

            (result).to_jsval(cx, rval);
            return true;
        })
    }

    fn count(this: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
        generic_static_method(this, args, context, 1, |cx, args, rval| {
            let global = the_global(cx);
            let argc = args.argc();
            let arg0: DOMString = if args.get(0).is_undefined() {
                DOMString::from_static("default")
            } else {
                match FromJSValConvertible::from_jsval(
                    cx,
                    args.get(0),
                    StringificationBehavior::Default,
                ) {
                    Ok(ConversionResult::Success(value)) => value,
                    Ok(ConversionResult::Failure(error)) => {
                        throw_type_error(cx, error.as_ref());
                        return false;
                    },
                    _ => {
                        return false;
                    },
                }
            };
            let result: () = Console_Count(&global, arg0);

            (result).to_jsval(cx, rval);
            return true;
        })
    }

    /// What `consoleMethods::Log` of the embedder does: writes down the number of the arguments.
    fn Console_Log(_global: &Window, messages: Vec<js::rust::HandleValue>) {
        NOTES.with(|notes| notes.borrow_mut().push(format!("log:{}", messages.len())));
    }

    fn Console_Count(_global: &Window, label: DOMString) {
        NOTES.with(|notes| notes.borrow_mut().push(format!("count:{label}")));
    }

    /// `BindingTables::<D>::STATIC_MEMBERS`.
    pub(super) const STATIC_MEMBERS: &[Member] = &[
        Member {
            name: "log",
            length: 0,
            function: Function::Method(log),
            attributes: Attributes::OPERATION,
            condition: None,
        },
        Member {
            name: "count",
            length: 0,
            function: Function::Method(count),
            attributes: Attributes::OPERATION,
            condition: None,
        },
    ];

    pub fn DefineDOMInterface(cx: &mut JSContext, global: HandleObject) {
        define_dom_interface(
            cx,
            global,
            ProtoOrIfaceIndex::Constructor(PrototypeList::Constructor::Console),
            CreateInterfaceObjects,
            ConstructorEnabled,
        )
    }

    pub fn ConstructorEnabled(cx: &mut JSContext, aObj: HandleObject) -> bool {
        is_exposed_in(
            cx,
            aObj,
            Globals::TEST_WORKER_GLOBAL_SCOPE | Globals::WINDOW,
        )
    }

    fn CreateInterfaceObjects(cx: &mut JSContext, global: HandleObject) {
        create_namespace_interface_objects(
            cx,
            NamespaceInit {
                members: STATIC_MEMBERS,
                constants: &[],
                constructor_name: PrototypeList::Constructor::Console,
                name: "console",
            },
            global,
        );
    }
}

/// `InterfaceObjectMap::MAP`, as far as this file goes: what `define_all_exposed_interfaces::<D>` defines.
static INTERFACES: [Interface; 3] = [
    Interface {
        define: window::DefineDOMInterface,
        enabled: window::ConstructorEnabled,
    },
    Interface {
        define: worker::DefineDOMInterface,
        enabled: worker::ConstructorEnabled,
    },
    Interface {
        define: console::DefineDOMInterface,
        enabled: console::ConstructorEnabled,
    },
];

// --- What the generated `Wrap` makes -----------------------------------------------------------------

fn origin() -> servo_url::MutableOrigin {
    servo_url::MutableOrigin::new(servo_url::ImmutableOrigin::new_opaque())
}

/// Runs `test` with a page whose script runs in the global of `root`, which is the wrapper that the object has in
/// the world `world` (every global of a page, a worker's included, is world 0, `PAGE_WORLD`: decision D6 of
/// milestone 4).
fn run_in<T: DomObject, R>(
    cx: &mut JSContext,
    root: &T,
    world: u32,
    test: impl FnOnce(&mut Page<'_>) -> R,
) -> R {
    let pointer = existing_wrapper(root, world).expect("a global is its own wrapper");
    rooted!(&in(cx) let global = pointer.as_ptr());
    let mut page = Page::in_global(cx, global.handle());
    test(&mut page)
}

/// A new window as the generated `Wrap` makes it, as world `world`.
fn new_window(cx: &mut JSContext) -> DomRoot<Window> {
    window::Wrap(cx, &origin(), Box::new(Window::for_a_test()))
}

// --- The tests ---------------------------------------------------------------------------------------

#[test]
fn a_global_is_a_realm_that_is_a_world_and_its_global_object_is_the_wrapper() {
    with_page(|page| {
        let cx = page.cx();
        let root = new_window(cx);
        run_in(cx, &*root, 0, |page| {
            assert_eq!(page.world_number(), Some(0));
            // `globalThis` and the top level's `this` of a window are its proxy (decision D3 of milestone 5), which
            // forwards to the global object (`window_proxy.rs` tests it); the DOM object is what the global wraps. The
            // global of a worker is its own `this` as well.
            page.check("return globalThis === this && typeof this === 'object';");
            page.check("return Object.getPrototypeOf(globalThis) === Window.prototype;");
            page.check("return globalThis instanceof Window;");
            page.check("return Object.prototype.toString.call(globalThis) === '[object Window]';");
            page.check("return globalThis.globalThis === globalThis;");
            let global = page.global_object();
            let found = unwrap_dom::<Window>(&global).expect("script's global is the window");
            assert!(std::ptr::eq(&*found, &*root));
        });
    });
}

#[test]
fn a_globals_members_are_its_own_properties_and_not_its_prototypes() {
    with_page(|page| {
        let cx = page.cx();
        let root = new_window(cx);
        run_in(cx, &*root, 0, |page| {
            // The attribute, the operation and the constant are own properties of the global, with the attributes
            // that WebIDL gives a member of an interface, and the prototype object has none of them.
            page.check(
                "const name = Object.getOwnPropertyDescriptor(globalThis, 'name');
                 return typeof name.get === 'function' && typeof name.set === 'function'
                     && name.enumerable === true && name.configurable === true;",
            );
            page.check(
                "const note = Object.getOwnPropertyDescriptor(globalThis, 'note');
                 return typeof note.value === 'function' && note.writable === true
                     && note.enumerable === true && note.configurable === true && note.value.length === 1;",
            );
            page.check(
                "const answer = Object.getOwnPropertyDescriptor(globalThis, 'ANSWER');
                 return answer.value === 42 && answer.writable === false && answer.enumerable === true
                     && answer.configurable === false && Window.ANSWER === 42 && Window.prototype.ANSWER === 42;",
            );
            page.check(
                "return !Window.prototype.hasOwnProperty('name') && !Window.prototype.hasOwnProperty('note')
                     && !Window.prototype.hasOwnProperty('window');",
            );
            // A member that is called on the global as a plain call has no `this`: the global is it.
            page.check("note('plain'); globalThis.note('method'); return true;");
            NOTES.with(|notes| assert_eq!(*notes.borrow(), ["plain", "method"]));
            // An attribute is read and assigned through the global, and sloppy code assigns it as a variable.
            page.check(
                "name = 'assigned'; return name === 'assigned' && globalThis.name === 'assigned';",
            );
            NAME.with(|name| assert_eq!(*name.borrow(), "assigned"));
            // A getter of the interface is a function that only a window can be the `this` of.
            page.check(
                "const get = Object.getOwnPropertyDescriptor(globalThis, 'name').get;
                 try { get.call({}); return false; } catch (error) { return error instanceof TypeError; }",
            );
        });
        NOTES.with(|notes| notes.borrow_mut().clear());
    });
}

#[test]
fn an_unforgeable_member_of_a_global_cannot_be_deleted_or_redefined() {
    with_page(|page| {
        let cx = page.cx();
        let root = new_window(cx);
        run_in(cx, &*root, 0, |page| {
            page.check(
                "const window = Object.getOwnPropertyDescriptor(globalThis, 'window');
                 return typeof window.get === 'function' && window.set === undefined
                     && window.enumerable === true && window.configurable === false;",
            );
            // What script tries below is refused, by the proxy or by the global object.
            // The getter gives the global itself, which is the same object that script has.
            page.check("return window === globalThis && globalThis.window.window === globalThis;");
            assert!(page.throws(
                "TypeError",
                "(() => { 'use strict'; delete globalThis.window; })();"
            ));
            assert!(page.throws(
                "TypeError",
                "Object.defineProperty(globalThis, 'window', { value: 1 });"
            ));
            assert!(page.throws(
                "TypeError",
                "(() => { 'use strict'; globalThis.window = 1; })();"
            ));
            // It is on the global and not in a holder that the prototype object has.
            page.check("return !Window.prototype.hasOwnProperty('window');");
        });
    });
}

#[test]
fn the_interface_objects_of_the_global_are_defined_when_the_realm_is_made() {
    with_page(|page| {
        let cx = page.cx();
        let root = new_window(cx);
        run_in(cx, &*root, 0, |page| {
            // The lazy hooks of SpiderMonkey's global are not used: every interface that the global exposes is a
            // property of it as soon as `Wrap` has returned, not enumerable, as WebIDL says.
            page.check(
                "const window = Object.getOwnPropertyDescriptor(globalThis, 'Window');
                 return typeof window.value === 'function' && window.writable === true
                     && window.enumerable === false && window.configurable === true;",
            );
            page.check("return Object.getOwnPropertyNames(globalThis).includes('Window');");
            page.check("return !Object.keys(globalThis).includes('Window');");
            page.check("return Window.prototype.constructor === Window;");
            // What this global does not expose is not there.
            page.check("return typeof TestWorkerGlobalScope === 'undefined';");
            // The standard classes of the realm are Boa's own, and they are this realm's.
            page.check("return typeof Object === 'function' && typeof Array === 'function';");
        });
    });
}

#[test]
fn a_worker_global_exposes_what_its_exposed_says_and_nothing_else() {
    with_page(|page| {
        let cx = page.cx();
        let root = TestWorkerGlobalScope::for_a_test();
        let root = worker::Wrap(cx, &origin(), Box::new(root));
        run_in(cx, &*root, 0, |page| {
            assert_eq!(page.world_number(), Some(0));
            page.check("return typeof TestWorkerGlobalScope === 'function';");
            page.check("return globalThis instanceof TestWorkerGlobalScope;");
            page.check(
                "return Object.getPrototypeOf(globalThis) === TestWorkerGlobalScope.prototype;",
            );
            // `Exposed=Window` is not here, `Exposed=*` is.
            page.check("return typeof Window === 'undefined';");
            page.check("return typeof console === 'object' && typeof console.log === 'function';");
            // The member of the worker's global is its own property, and the window's are not there.
            page.check(
                "const label = Object.getOwnPropertyDescriptor(globalThis, 'label');
                 return typeof label.get === 'function' && label.set === undefined
                     && globalThis.label === 'worker' && !('note' in globalThis) && !('ANSWER' in globalThis);",
            );
        });
    });
}

#[test]
fn two_windows_are_two_realms_of_the_page_world_that_share_no_object_but_a_wrapper() {
    with_page(|page| {
        let cx = page.cx();
        let first = new_window(cx);
        let second = new_window(cx);
        // Each is the global of a realm of its own, and both are the page world (decision D6 of milestone 4).
        run_in(cx, &*first, 0, |page| {
            assert_eq!(page.world_number(), Some(0));
            page.check("globalThis.mark = 'first'; return true;");
            page.check("return typeof second === 'undefined';");
        });
        run_in(cx, &*second, 0, |page| {
            assert_eq!(page.world_number(), Some(0));
            page.check("return typeof mark === 'undefined';");
            page.check("return typeof Window === 'function';");
        });
        // The same DOM object asked for from the two realms is one object, as it is for two same-origin frames: the
        // wrapper that it has in the page world, which here is the first window's global.
        let a = existing_wrapper(&*first, 0).expect("first");
        let b = existing_wrapper(&*second, 0).expect("second");
        assert_ne!(a, b);
        let in_first = {
            let mut realm = AutoRealm::new(cx, a);
            wrap_object(&*first, &mut realm)
        };
        let in_second = {
            let mut realm = AutoRealm::new(cx, b);
            wrap_object(&*first, &mut realm)
        };
        assert_eq!(in_first, in_second);
        assert_eq!(wrapper_world(&in_first), Some(0));
        assert!(
            unwrap_dom::<Window>(&in_second).is_some_and(|found| std::ptr::eq(&*found, &*first))
        );
        // Each global has the prototype object of its own realm.
        let second_global = {
            let mut realm = AutoRealm::new(cx, b);
            wrap_object(&*second, &mut realm)
        };
        assert_ne!(in_first.prototype(), second_global.prototype());
    });
}

#[test]
fn the_members_of_a_namespace_are_its_own_properties_and_find_the_global_of_their_realm() {
    with_page(|page| {
        let cx = page.cx();
        let root = new_window(cx);
        run_in(cx, &*root, 0, |page| {
            page.check("return Object.prototype.toString.call(console) === '[object console]';");
            page.check(
                "const log = Object.getOwnPropertyDescriptor(console, 'log');
                 return typeof log.value === 'function' && log.writable && log.enumerable && log.configurable;",
            );
            // Its prototype is an empty object of its own, whose prototype is `Object.prototype`.
            page.check(
                "const p = Object.getPrototypeOf(console);
                 return p !== Object.prototype && Object.getPrototypeOf(p) === Object.prototype &&
                     Reflect.ownKeys(p).length === 0;",
            );
            page.check("return Object.keys(console).join() === 'log,count';");
            // The name is a property of the global that is not enumerable.
            page.check(
                "const d = Object.getOwnPropertyDescriptor(globalThis, 'console');
                 return d.value === console && d.writable && d.configurable && !d.enumerable;",
            );
            // A member needs no `this`: it is called detached, and it finds the window of its realm.
            page.check("const { log } = console; log('a', 1, {}); console.count(); console.count('x'); return true;");
            NOTES.with(|notes| assert_eq!(*notes.borrow(), ["log:3", "count:default", "count:x"]));
            SEEN.with(|seen| {
                let seen = seen.borrow();
                let seen = seen.as_ref().expect("a member was called");
                assert!(std::ptr::eq(&**seen, &*root));
            });
        });
        NOTES.with(|notes| notes.borrow_mut().clear());
        SEEN.with(|seen| *seen.borrow_mut() = None);
    });
}

#[test]
fn a_namespace_in_each_world_is_its_own_object() {
    with_page(|page| {
        let cx = page.cx();
        let first = new_window(cx);
        let second = worker::Wrap(cx, &origin(), Box::new(TestWorkerGlobalScope::for_a_test()));
        let in_first = run_in(cx, &*first, 0, |page| {
            page.check("globalThis.keep = console; return true;");
            page.eval_object("console")
        });
        let in_second = run_in(cx, &*second, 0, |page| {
            page.check("return typeof keep === 'undefined';");
            page.check(
                "return Object.getOwnPropertyDescriptor(globalThis, 'console').value === console;",
            );
            page.eval_object("console")
        });
        assert_ne!(in_first, in_second);
    });
}
