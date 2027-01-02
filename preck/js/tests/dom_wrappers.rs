// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `js::dom`, part 2: wrappers, worlds and the `Reflector` (issue 9 of
//! `docs/design/boa-swap/milestone-2.md`).
//!
//! Checks 1 to 10 and 16 of the probe behind the plan
//! (`docs/design/boa-swap/probe/src/bin/worlds.rs`) are here as tests of the real thing, in
//! the order and with the scripts of the probe: the numbers in the names are the probe's. Checks
//! 11 to 15, which are about inheritance and the handles, are in `dom_handles.rs`. The rest is
//! what the issue asks for beside them: three worlds and not two, a wrapper made in a second and
//! a third world and entered with `AutoRealm`, the 20 MiB of associated memory, and what
//! `get_jsobject` says before and after reflecting.
//!
//! The model is the probe's, with `Reflector` where the probe kept its own table: a `Node` that
//! has children, an `Element` and a `Document` that start with one, each a `#[repr(C)]` struct
//! that starts with the reflector. The native functions of the worlds are Boa's own (the
//! stand-in has no script interface to define them with before milestone 3), and use
//! `js::dom::wrap_object` and `unwrap_dom_value`.
//!
//! Every test runs on a thread of its own, with a runtime (and so a collector and a count) of its
//! own, and ends by checking that no DOM object and no wrapper is alive.
//!
//! Boa only: there is no `js::dom` under the feature `spidermonkey`.

#![cfg(all(feature = "boa", target_pointer_width = "64"))]

use std::cell::RefCell;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr::{self, NonNull};
use std::rc::Rc;
use std::sync::{Mutex, OnceLock, mpsc};

use boa_engine::gc::{GcRefCell, control, empty_trace, external_memory, force_collect};
use boa_engine::object::{FunctionObjectBuilder, JsObject, ObjectInitializer};
use boa_engine::prelude::{Finalize, Trace};
use boa_engine::property::Attribute;
use boa_engine::{
    Context, JsArgs, JsNativeError, JsResult, JsString, JsValue, NativeFunction, Source, js_string,
};
use js::context::JSContext;
use js::dom::interface::{Arguments, InterfaceSpec, PrototypeBase, create_interface, native_call};
use js::dom::{
    AssociatedMemory, Dom, DomObject, DomRoot, DomStruct, HasPrototype, Inherits,
    MaybeUnreflectedDom, PrototypeInitializer, Reflector, WeakReferenceable,
    collect_at_every_allocation, install_world, live_objects, live_wrappers, reflect_dom_object,
    set_world_document, set_world_prototype, testing, unwrap_dom, unwrap_dom_value,
    value_for_script, world_document, world_number, wrap, wrap_object, wrapper_realm,
    wrapper_world,
};
use js::jsapi::{ExceptionStackBehavior, JSObject, OnNewGlobalHookOption};
use js::realm::AutoRealm;
use js::rust::wrappers2::{JS_NewGlobalObject, JS_SetPendingException};
use js::rust::{JSEngine, JSEngineHandle, RealmOptions, Runtime, SIMPLE_GLOBAL_CLASS};

// --- The model --------------------------------------------------------------------------------

const NODE_ID: u16 = 1;
const ELEMENT_ID: u16 = 2;
const DOCUMENT_ID: u16 = 3;
const BLOB_ID: u16 = 4;

thread_local! {
    /// The names of the objects of this thread that have been freed.
    static FREED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// Records its name when the allocation it sits in is freed. It holds no handle.
struct Canary(String);

impl Drop for Canary {
    fn drop(&mut self) {
        // When a thread ends, the collector frees what is left while the thread's other state
        // is being destroyed, and the list may be gone by then.
        let _ = FREED.try_with(|freed| freed.borrow_mut().push(self.0.clone()));
    }
}

impl Finalize for Canary {}

// SAFETY: a name holds no handle of the collector.
unsafe impl Trace for Canary {
    empty_trace!();
}

fn freed(name: &str) -> bool {
    FREED.with(|freed| freed.borrow().iter().any(|n| n == name))
}

#[repr(C)]
#[derive(Trace, Finalize)]
struct Node {
    reflector: Reflector,
    canary: Canary,
    children: GcRefCell<Vec<Dom<Node>>>,
}

#[repr(C)]
#[derive(Trace, Finalize)]
struct Element {
    node: Node,
    #[unsafe_ignore_trace]
    tag: String,
}

#[repr(C)]
#[derive(Trace, Finalize)]
struct Document {
    node: Node,
}

/// An object with a large buffer on the Rust side, as the plan's `Blob`.
#[repr(C)]
#[derive(Trace, Finalize)]
struct Blob {
    reflector: Reflector<AssociatedMemory>,
}

// SAFETY (all the `DomStruct`, `DomObject` and `Inherits` impls below): each struct is
// `#[repr(C)]`, aligned to 8, starts with a `Reflector` (directly or through its parent), and
// is only made by the functions below, which put it in the collector at once.
unsafe impl DomStruct for Node {}
unsafe impl DomStruct for Element {}
unsafe impl DomStruct for Document {}
unsafe impl DomStruct for Blob {}

// SAFETY: see above; `derives` is the table of the model: `Node` is the parent of the others.
unsafe impl DomObject for Node {
    type ReflectorType = ();

    fn reflector(&self) -> &Reflector {
        &self.reflector
    }

    fn derives(proto_id: u16) -> bool {
        matches!(proto_id, NODE_ID | ELEMENT_ID | DOCUMENT_ID)
    }
}

// SAFETY: as above.
unsafe impl DomObject for Element {
    type ReflectorType = ();

    fn reflector(&self) -> &Reflector {
        self.node.reflector()
    }

    fn derives(proto_id: u16) -> bool {
        proto_id == ELEMENT_ID
    }
}

// SAFETY: as above.
unsafe impl DomObject for Document {
    type ReflectorType = ();

    fn reflector(&self) -> &Reflector {
        self.node.reflector()
    }

    fn derives(proto_id: u16) -> bool {
        proto_id == DOCUMENT_ID
    }
}

// SAFETY: as above.
unsafe impl DomObject for Blob {
    type ReflectorType = AssociatedMemory;

    fn reflector(&self) -> &Reflector<AssociatedMemory> {
        &self.reflector
    }

    fn derives(proto_id: u16) -> bool {
        proto_id == BLOB_ID
    }
}

// SAFETY: both start with a `Node`, and `is_instance` asks the object's prototype id.
unsafe impl Inherits<Node> for Element {
    fn is_instance(node: &Node) -> bool {
        Element::derives(node.reflector.proto_id())
    }
}

// SAFETY: as above.
unsafe impl Inherits<Node> for Document {
    fn is_instance(node: &Node) -> bool {
        Document::derives(node.reflector.proto_id())
    }
}

impl PrototypeInitializer for Node {
    fn set_proto_id(&mut self, id: u16) {
        PrototypeInitializer::set_proto_id(&mut self.reflector, id);
    }
}

impl PrototypeInitializer for Element {
    fn set_proto_id(&mut self, id: u16) {
        self.node.set_proto_id(id);
    }
}

impl PrototypeInitializer for Document {
    fn set_proto_id(&mut self, id: u16) {
        self.node.set_proto_id(id);
    }
}

impl PrototypeInitializer for Blob {
    fn set_proto_id(&mut self, id: u16) {
        PrototypeInitializer::set_proto_id(&mut self.reflector, id);
    }
}

impl HasPrototype for Element {
    const PROTOTYPE_ID: u16 = ELEMENT_ID;
}

impl HasPrototype for Document {
    const PROTOTYPE_ID: u16 = DOCUMENT_ID;
}

impl HasPrototype for Blob {
    const PROTOTYPE_ID: u16 = BLOB_ID;
}

fn node(name: &str) -> Node {
    Node {
        reflector: Reflector::new(),
        canary: Canary(name.to_owned()),
        children: GcRefCell::new(Vec::new()),
    }
}

fn element_value(tag: &str) -> Element {
    Element {
        node: node(tag),
        tag: tag.to_owned(),
    }
}

fn document_value() -> Document {
    Document {
        node: node("document"),
    }
}

/// An element that is in the collector and not reflected.
fn new_element(tag: &str) -> DomRoot<Element> {
    MaybeUnreflectedDom::from_box(Box::new(element_value(tag))).into_root()
}

fn new_blob() -> DomRoot<Blob> {
    MaybeUnreflectedDom::from_box(Box::new(Blob {
        reflector: Reflector::new(),
    }))
    .into_root()
}

// --- The natives of a world ---------------------------------------------------------------------

fn node_of(value: &JsValue) -> JsResult<DomRoot<Node>> {
    unwrap_dom_value::<Node>(value)
        .ok_or_else(|| JsNativeError::typ().with_message("not a Node").into())
}

fn get_document(_: &JsValue, _: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let document = world_document::<Document>(context).expect("the world has a document");
    Ok(wrap_object(&*document, context).into())
}

fn create_element(_: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let tag = args
        .get_or_undefined(0)
        .to_string(context)?
        .to_std_string_escaped();
    let element = new_element(&tag);
    Ok(wrap_object(&*element, context).into())
}

fn tag_name(this: &JsValue, _: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    Ok(match unwrap_dom_value::<Element>(this) {
        Some(element) => JsString::from(element.tag.as_str()).into(),
        None => JsValue::null(),
    })
}

fn first_child(this: &JsValue, _: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let node = node_of(this)?;
    let first = node.children.borrow().first().cloned();
    Ok(match first {
        Some(child) => wrap_object(&*child, context).into(),
        None => JsValue::null(),
    })
}

fn append_child(this: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let node = node_of(this)?;
    let child = node_of(args.get_or_undefined(0))?;
    node.children.borrow_mut().push(Dom::from(child));
    Ok(args.get_or_undefined(0).clone())
}

fn remove_children(this: &JsValue, _: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    node_of(this)?.children.borrow_mut().clear();
    Ok(JsValue::undefined())
}

/// Makes the current realm a world: its number, its prototypes (one for nodes, one for elements
/// that is derived from it), its document, and the two globals that script uses.
fn set_up_world(context: &mut Context, number: u32, document: &Document) -> JsResult<()> {
    install_world(context, number);
    let getter = |f, context: &mut Context| {
        FunctionObjectBuilder::new(context.realm(), NativeFunction::from_fn_ptr(f)).build()
    };
    let first_child = getter(first_child, context);
    let tag_name = getter(tag_name, context);
    let node_prototype = ObjectInitializer::new(context)
        .accessor(
            js_string!("firstChild"),
            Some(first_child),
            None,
            Attribute::all(),
        )
        .function(
            NativeFunction::from_fn_ptr(append_child),
            js_string!("appendChild"),
            1,
        )
        .function(
            NativeFunction::from_fn_ptr(remove_children),
            js_string!("removeChildren"),
            0,
        )
        .build();
    let element_prototype = ObjectInitializer::new(context)
        .accessor(
            js_string!("tagName"),
            Some(tag_name),
            None,
            Attribute::all(),
        )
        .build();
    assert!(element_prototype.set_prototype(Some(node_prototype.clone())));
    context.register_global_property(
        js_string!("NodePrototype"),
        node_prototype.clone(),
        Attribute::all(),
    )?;
    context.register_global_property(
        js_string!("ElementPrototype"),
        element_prototype.clone(),
        Attribute::all(),
    )?;
    set_world_prototype(context, NODE_ID, &node_prototype);
    set_world_prototype(context, ELEMENT_ID, &element_prototype);
    set_world_prototype(context, DOCUMENT_ID, &node_prototype);
    set_world_document(context, document);
    context.register_global_builtin_callable(
        js_string!("getDocument"),
        0,
        NativeFunction::from_fn_ptr(get_document),
    )?;
    context.register_global_builtin_callable(
        js_string!("createElement"),
        1,
        NativeFunction::from_fn_ptr(create_element),
    )?;
    Ok(())
}

// --- The harness --------------------------------------------------------------------------------

/// A handle to the engine, which starts once in a process: a thread of its own owns it for as
/// long as the process lives, and every test thread takes a handle for its runtime.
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

/// The count of live DOM objects. Tests are debug builds, which count; a release build of them
/// needs the feature `dom-live-count`.
fn live() -> usize {
    live_objects().expect(
        "this build does not count live DOM objects: test a debug build, or add --features dom-live-count",
    )
}

fn live_wrapper_count() -> usize {
    live_wrappers().expect("this build does not count wrappers: see `live`")
}

/// The worlds of a test: one realm each, with a global that a `Heap` holds, and a document that
/// all of them share.
struct Worlds {
    // Boxed so that a `Heap` stays where it is while handles to it are in use.
    #[expect(clippy::vec_box)]
    globals: Vec<Box<js::jsapi::Heap<*mut JSObject>>>,
    document: DomRoot<Document>,
}

impl Worlds {
    /// Makes `count` worlds, numbered from 0 (the page's), all with the one document.
    fn new(cx: &mut JSContext, count: u32) -> Worlds {
        let document = MaybeUnreflectedDom::from_box(Box::new(document_value())).into_root();
        let options = RealmOptions::default();
        let mut globals = Vec::new();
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
            globals.push(js::jsapi::Heap::boxed(global));
            let worlds = Worlds {
                globals: Vec::new(),
                document: document.clone(),
            };
            let heap = &globals[number as usize];
            worlds.in_global(cx, heap.get(), |context| {
                set_up_world(context, number, &document).expect("a world can be set up");
            });
        }
        Worlds { globals, document }
    }

    fn in_global<R>(
        &self,
        cx: &mut JSContext,
        global: *mut JSObject,
        f: impl FnOnce(&mut Context) -> R,
    ) -> R {
        let target = NonNull::new(global).expect("a global");
        let mut realm = AutoRealm::new(cx, target);
        f(js::interop::context(&mut realm))
    }

    /// Runs `f` with Boa's context, in the realm of world `world`.
    fn run<R>(&self, cx: &mut JSContext, world: usize, f: impl FnOnce(&mut Context) -> R) -> R {
        self.in_global(cx, self.globals[world].get(), f)
    }

    /// Evaluates `code` in a world and returns what it gives, which must be a boolean.
    #[track_caller]
    fn check(&self, cx: &mut JSContext, world: usize, code: &str) -> bool {
        self.run(cx, world, |context| {
            match context.eval(Source::from_bytes(code)) {
                Ok(value) => value
                    .as_boolean()
                    .unwrap_or_else(|| panic!("not a boolean: {code}")),
                Err(error) => panic!("script failed in world {world}: {error}\n{code}"),
            }
        })
    }

    /// Evaluates `code` in a world and drops what it gives.
    #[track_caller]
    fn eval(&self, cx: &mut JSContext, world: usize, code: &str) {
        self.run(cx, world, |context| {
            if let Err(error) = context.eval(Source::from_bytes(code)) {
                panic!("script failed in world {world}: {error}\n{code}");
            }
        });
    }

    /// The wrapper of the document in a world, as Boa's object.
    fn document_wrapper(&self, cx: &mut JSContext, world: usize) -> JsObject {
        let document = self.document.clone();
        self.run(cx, world, |context| wrap_object(&*document, context))
    }
}

/// Runs `test` on a thread of its own, with a runtime, and then shuts the thread down and checks
/// that no DOM object and no wrapper is left alive once the runtime has gone (issue 14).
#[track_caller]
fn on_a_thread_of_its_own(test: impl FnOnce(&mut JSContext) + Send + 'static) {
    let report = testing::on_a_thread_of_its_own(move || {
        let mut runtime = Runtime::new(engine_handle());
        test(runtime.cx());
        // The runtime collects what is left when it ends (`Runtime::drop`).
        drop(runtime);
    });
    assert_eq!(
        report.live_wrappers,
        Some(0),
        "the test leaves a wrapper alive"
    );
}

// --- The probe's checks 1 to 10: wrappers and worlds -----------------------------------------

/// Check 1.
#[test]
fn check_01_page_world_the_same_dom_object_gives_the_same_wrapper() {
    on_a_thread_of_its_own(|cx| {
        let worlds = Worlds::new(cx, 2);
        assert!(worlds.check(cx, 0, "getDocument() === getDocument()"));
        // From Rust too: the pointer is the same, for as long as the object lives.
        let document = worlds.document.clone();
        let (first, second) = worlds.run(cx, 0, |context| {
            (wrap(&*document, context), wrap(&*document, context))
        });
        assert_eq!(first, second);
        assert!(!first.is_null());
    });
}

/// Check 2.
#[test]
fn check_02_isolated_world_the_same_dom_object_gives_the_same_wrapper() {
    on_a_thread_of_its_own(|cx| {
        let worlds = Worlds::new(cx, 2);
        assert!(worlds.check(cx, 1, "getDocument() === getDocument()"));
    });
}

/// Check 3.
#[test]
fn check_03_the_two_worlds_get_different_wrappers_for_one_dom_object() {
    on_a_thread_of_its_own(|cx| {
        let worlds = Worlds::new(cx, 2);
        let page = worlds.document_wrapper(cx, 0);
        let isolated = worlds.document_wrapper(cx, 1);
        assert!(!JsObject::equals(&page, &isolated));
        assert_eq!(wrapper_world(&page), Some(0));
        assert_eq!(wrapper_world(&isolated), Some(1));
        // Both are wrappers of the one DOM object.
        let from_page = unwrap_dom::<Document>(&page).expect("the page's wrapper");
        let from_isolated = unwrap_dom::<Document>(&isolated).expect("the isolated wrapper");
        assert!(from_page == from_isolated);
        assert!(from_page == worlds.document);
        assert_eq!(live_wrapper_count(), 2);
    });
}

/// Check 4.
#[test]
fn check_04_a_property_on_a_wrapper_or_a_global_is_not_seen_in_the_other_world() {
    on_a_thread_of_its_own(|cx| {
        let worlds = Worlds::new(cx, 2);
        worlds.eval(
            cx,
            0,
            "getDocument().secret = 'page data'; globalThis.leak = 1;",
        );
        assert!(worlds.check(
            cx,
            1,
            "typeof getDocument().secret === 'undefined' && typeof leak === 'undefined'"
        ));
        assert!(worlds.check(cx, 0, "getDocument().secret === 'page data' && leak === 1"));
    });
}

/// Check 5.
#[test]
fn check_05_patching_prototypes_in_the_page_does_not_reach_the_isolated_world() {
    on_a_thread_of_its_own(|cx| {
        let worlds = Worlds::new(cx, 2);
        worlds.eval(
            cx,
            0,
            "NodePrototype.appendChild = function () { throw new Error('patched by the page'); };\
             Object.prototype.polluted = true; Array.prototype.push = null;",
        );
        assert!(worlds.check(
            cx,
            1,
            "var d = createElement('div'); getDocument().appendChild(d);\
             typeof ({}).polluted === 'undefined' && typeof [].push === 'function' && getDocument().firstChild === d"
        ));
        // And the patch is in the page, where it was made.
        assert!(worlds.check(
            cx,
            0,
            "typeof ({}).polluted !== 'undefined' && [].push === null"
        ));
    });
}

/// Check 6.
#[test]
fn check_06_a_dom_change_made_in_one_world_is_visible_in_the_other() {
    on_a_thread_of_its_own(|cx| {
        let worlds = Worlds::new(cx, 2);
        worlds.eval(
            cx,
            1,
            "var d = createElement('div'); getDocument().appendChild(d);",
        );
        assert!(worlds.check(cx, 0, "getDocument().firstChild.tagName === 'div'"));
    });
}

/// Check 7.
#[test]
fn check_07_a_wrapper_with_no_script_reference_keeps_its_properties() {
    on_a_thread_of_its_own(|cx| {
        let worlds = Worlds::new(cx, 2);
        worlds.eval(
            cx,
            1,
            "var d = createElement('div'); getDocument().appendChild(d);\
             getDocument().firstChild.mark = 42; d = undefined;",
        );
        let wrappers = live_wrapper_count();
        force_collect();
        assert!(worlds.check(cx, 1, "getDocument().firstChild.mark === 42"));
        assert!(!freed("div"));
        assert_eq!(
            live_wrapper_count(),
            wrappers,
            "no wrapper was freed: the DOM object holds them"
        );
    });
}

/// Checks 8 and 9, which the probe runs one after the other.
#[test]
fn check_08_and_09_an_object_out_of_the_tree_stays_alive_while_one_world_holds_its_wrapper() {
    on_a_thread_of_its_own(|cx| {
        let worlds = Worlds::new(cx, 2);
        worlds.eval(
            cx,
            0,
            "var d = createElement('div'); getDocument().appendChild(d); d = undefined;",
        );
        worlds.eval(
            cx,
            1,
            "getDocument().firstChild.mark = 42;\
             globalThis.keep = getDocument().firstChild; getDocument().removeChildren();",
        );
        force_collect();
        assert!(
            !freed("div"),
            "alive while the isolated world holds its wrapper"
        );
        // Check 9: and it is still usable through that wrapper.
        assert!(worlds.check(cx, 1, "keep.tagName === 'div' && keep.mark === 42"));
    });
}

/// Check 10: the whole of the probe's lifetime story, with the number of wrappers counted.
#[test]
fn check_10_with_no_reference_left_the_object_and_its_wrappers_in_both_worlds_are_freed() {
    on_a_thread_of_its_own(|cx| {
        let worlds = Worlds::new(cx, 2);
        // The page makes the div and puts it in the document; the isolated world looks it up.
        worlds.eval(
            cx,
            0,
            "var d = createElement('div'); getDocument().appendChild(d); d = undefined;",
        );
        worlds.eval(
            cx,
            1,
            "getDocument().firstChild.mark = 42; globalThis.keep = getDocument().firstChild;\
             getDocument().removeChildren();",
        );
        // The document's wrappers in the two worlds, and the div's.
        assert_eq!(live_wrapper_count(), 4);
        force_collect();
        assert!(!freed("div"));
        assert_eq!(live_wrapper_count(), 4);

        worlds.eval(cx, 1, "keep = undefined;");
        force_collect();
        assert!(freed("div"), "the DOM object is freed");
        assert_eq!(
            live_wrapper_count(),
            2,
            "and so are its two wrappers; the document's stay"
        );
        assert!(!freed("document"));
    });
}

// --- A weak reference to a reflected object (issue 12) --------------------------------------------

// What the binding generator writes for an interface marked `weakReferenceable`.
impl WeakReferenceable for Node {}
impl WeakReferenceable for Element {}

/// The weak reference of an object that has wrappers in two worlds does not keep it alive, nor
/// do its wrappers (which hold the object, and which the object holds) keep it alive by
/// themselves: what holds it is what script holds. The case that a plain object does not have:
/// the object and its wrappers are a cycle, and the weak reference's target is part of it.
#[test]
fn a_weak_reference_to_a_reflected_object_does_not_keep_it_or_its_wrappers_alive() {
    on_a_thread_of_its_own(|cx| {
        let worlds = Worlds::new(cx, 2);
        worlds.eval(
            cx,
            0,
            "var d = createElement('div'); getDocument().appendChild(d); d = undefined;",
        );
        worlds.eval(cx, 1, "globalThis.keep = getDocument().firstChild;");
        let weak = {
            let first = worlds.document.node.children.borrow()[0].clone();
            first.downgrade()
        };
        // The document's wrappers in the two worlds, and the div's.
        assert_eq!(live_wrapper_count(), 4);
        force_collect();
        assert!(weak.is_alive(), "it is in the tree");

        // Out of the tree, it is held by the isolated world's wrapper.
        worlds.eval(cx, 0, "getDocument().removeChildren();");
        force_collect();
        assert!(
            weak.is_alive() && !freed("div"),
            "script in a world holds it"
        );
        let rooted = weak.root().expect("alive");
        assert_eq!(rooted.canary.0, "div");

        // The script lets go, and the weak reference's root holds it, with its wrappers.
        worlds.eval(cx, 1, "keep = undefined;");
        force_collect();
        assert!(!freed("div") && weak.is_alive(), "the root holds it");
        assert_eq!(live_wrapper_count(), 4, "and its two wrappers stay");

        // The root goes: the object and both wrappers are freed, and the weak reference is dead.
        drop(rooted);
        force_collect();
        assert!(freed("div"));
        assert!(!weak.is_alive() && weak.root().is_none());
        assert_eq!(live_wrapper_count(), 2, "the document's stay");
    });
}

// --- The probe's check 16: the cycle -----------------------------------------------------------

/// Check 16.
#[test]
fn check_16_a_cycle_through_dom_references_and_wrapper_properties_is_collected() {
    on_a_thread_of_its_own(|cx| {
        let worlds = Worlds::new(cx, 2);
        worlds.eval(
            cx,
            1,
            "var a = createElement('cycle-a'); var b = createElement('cycle-b');\
             a.appendChild(b); b.appendChild(a); a.other = b; b.other = a; a = b = undefined;",
        );
        assert_eq!(live_wrapper_count(), 2, "the two elements'");
        force_collect();
        assert!(freed("cycle-a") && freed("cycle-b"));
        assert_eq!(live_wrapper_count(), 0, "and their wrappers with them");
    });
}

// --- Three worlds ---------------------------------------------------------------------------------

/// The probe has two worlds. The table in a reflector has a row for each world beyond the page's,
/// so a third is the first case in which the table has more than one row.
#[test]
fn three_worlds_have_three_wrappers_that_share_nothing_but_the_dom() {
    on_a_thread_of_its_own(|cx| {
        let worlds = Worlds::new(cx, 3);

        // Identity in each world, difference across all three.
        let wrappers: Vec<JsObject> = (0..3).map(|w| worlds.document_wrapper(cx, w)).collect();
        for (world, wrapper) in wrappers.iter().enumerate() {
            assert!(worlds.check(cx, world, "getDocument() === getDocument()"));
            assert_eq!(wrapper_world(wrapper), Some(world as u32));
            let again = worlds.document_wrapper(cx, world);
            assert!(JsObject::equals(wrapper, &again));
        }
        for (one, other) in [(0, 1), (0, 2), (1, 2)] {
            assert!(!JsObject::equals(&wrappers[one], &wrappers[other]));
        }
        assert_eq!(live_wrapper_count(), 3);
        drop(wrappers);

        // Properties and globals are not shared.
        worlds.eval(
            cx,
            2,
            "getDocument().secret = 'third'; globalThis.leak = 3;",
        );
        for world in [0, 1] {
            assert!(worlds.check(
                cx,
                world,
                "typeof getDocument().secret === 'undefined' && typeof leak === 'undefined'"
            ));
        }

        // A patch of a prototype in the middle world reaches neither of the others.
        worlds.eval(
            cx,
            1,
            "NodePrototype.appendChild = function () { throw new Error('patched'); };\
             Object.prototype.polluted = true;",
        );
        for world in [0, 2] {
            assert!(worlds.check(
                cx,
                world,
                "typeof ({}).polluted === 'undefined' && NodePrototype.appendChild.name === 'appendChild'"
            ));
        }

        // A change to the DOM is seen in all three.
        worlds.eval(
            cx,
            2,
            "var d = createElement('div'); getDocument().appendChild(d);",
        );
        for world in 0..3 {
            assert!(worlds.check(cx, world, "getDocument().firstChild.tagName === 'div'"));
        }
        // The div has a wrapper in each world, and nothing frees them while the DOM holds it.
        assert_eq!(live_wrapper_count(), 6);
        worlds.eval(cx, 2, "d = undefined;");
        force_collect();
        assert!(!freed("div"));
        assert_eq!(live_wrapper_count(), 6);

        // Out of the tree, and held by no world: the object and its three wrappers go.
        worlds.eval(cx, 0, "getDocument().removeChildren();");
        force_collect();
        assert!(freed("div"));
        assert_eq!(live_wrapper_count(), 3, "the document's three are left");
    });
}

// --- A wrapper made in the second world, and entered ------------------------------------------

/// `AutoRealm::new` on a wrapper enters the realm of the wrapper's world, whatever the realm
/// that asked for the pointer, for the second world and the third.
#[test]
fn autorealm_on_a_wrapper_made_in_another_world_enters_that_world() {
    on_a_thread_of_its_own(|cx| {
        let worlds = Worlds::new(cx, 3);
        let element = new_element("p");

        for world in [1usize, 2] {
            // The wrapper is made in `world`, and its pointer is read from outside it.
            let pointer = worlds.run(cx, world, |context| wrap(&*element, context));
            let pointer = NonNull::new(pointer).expect("a wrapper");
            let mut entered = AutoRealm::new(cx, pointer);
            assert_eq!(world_number(&mut entered), Some(world as u32));
            assert_eq!(
                entered.current_realm().global().get(),
                worlds.globals[world].get(),
                "the global of the wrapper's world is the current global"
            );
            // The wrapper's data records the same realm that the stand-in does.
            // SAFETY: the element holds its wrapper, and the element is held.
            let object = unsafe { js::interop::pointer_to_object(pointer) };
            let recorded = wrapper_realm(&object).expect("a wrapper has a realm");
            assert_eq!(&recorded, js::interop::context(&mut entered).realm());
            drop(entered);
        }

        // The page world's wrapper of the same object enters the page.
        let pointer = worlds.run(cx, 0, |context| wrap(&*element, context));
        let mut entered = AutoRealm::new(cx, NonNull::new(pointer).expect("a wrapper"));
        assert_eq!(world_number(&mut entered), Some(0));
    });
}

/// A wrapper's realm is its world's, also when it is asked for from another realm: the first
/// pointer to a wrapper is made where the wrapper is.
#[test]
fn a_wrapper_asked_for_in_another_realm_still_enters_its_own() {
    on_a_thread_of_its_own(|cx| {
        let worlds = Worlds::new(cx, 2);
        let element = new_element("q");
        let wrapper = worlds.run(cx, 1, |context| wrap_object(&*element, context));
        // Script in the page world gets hold of the isolated world's wrapper (it must not, but
        // native code can), and asks for a pointer to it.
        let pointer = worlds.run(cx, 0, |context| {
            let realm = context.realm().clone();
            assert!(wrapper_realm(&wrapper).as_ref() != Some(&realm));
            wrap(&*element, context)
        });
        // That is the page's wrapper, not the isolated one; asking for the isolated one's
        // pointer from the page does not change the realm that it enters.
        let isolated = worlds.run(cx, 1, |context| wrap(&*element, context));
        assert_ne!(pointer, isolated);
        let mut entered = AutoRealm::new(cx, NonNull::new(isolated).expect("a wrapper"));
        assert_eq!(world_number(&mut entered), Some(1));
    });
}

// --- The reflector ------------------------------------------------------------------------------------

/// `get_jsobject()` is null until the object is reflected, and not null after, with no `cx` in
/// the call (decision D4).
#[test]
fn get_jsobject_is_not_null_after_reflecting_in_the_page_world() {
    on_a_thread_of_its_own(|cx| {
        let worlds = Worlds::new(cx, 2);
        // SAFETY: the `Heap` is alive, and the handle is used while it is.
        let page_global = unsafe { worlds.globals[0].handle() };

        let unreflected = new_element("e");
        assert!(unreflected.reflector().get_jsobject().get().is_null());
        assert_eq!(unreflected.reflector().proto_id(), ELEMENT_ID);

        let reflected = reflect_dom_object(cx, Box::new(element_value("r")), page_global);
        // Nothing here takes a context.
        let object = reflected.reflector().get_jsobject();
        assert!(!object.get().is_null());
        // It is the wrapper that `wrap` gives for the page world, and the slot is `rootable`.
        let wrapped = worlds.run(cx, 0, |context| wrap(&*reflected, context));
        assert_eq!(object.get(), wrapped);
        assert_eq!(reflected.reflector().rootable().get(), wrapped);
        let projected = js::dom::rooted_heap_handle(&*reflected, |e| e.reflector().rootable());
        assert_eq!(projected.get(), wrapped);
        assert_eq!(reflected.reflector().proto_id(), ELEMENT_ID);
        assert_eq!(live_wrapper_count(), 1);

        // It is the prototype of the element's interface, in the page world.
        assert!(worlds.check(
            cx,
            0,
            "Object.getPrototypeOf(createElement('x')) === ElementPrototype \
             && Object.getPrototypeOf(ElementPrototype) === NodePrototype"
        ));
        drop(unreflected);
    });
}

/// An object reflected in a world that is not the page's is refused, and one that is reflected
/// twice.
#[test]
fn reflecting_needs_the_page_world_and_happens_once() {
    on_a_thread_of_its_own(|cx| {
        let worlds = Worlds::new(cx, 2);
        // SAFETY: as above.
        let isolated_global = unsafe { worlds.globals[1].handle() };
        let refused = catch_unwind(AssertUnwindSafe(|| {
            reflect_dom_object(cx, Box::new(element_value("n")), isolated_global)
        }));
        assert!(refused.is_err(), "the isolated world is not the page");

        // SAFETY: as above.
        let page_global = unsafe { worlds.globals[0].handle() };
        let element = reflect_dom_object(cx, Box::new(element_value("o")), page_global);
        let wrapper = worlds.run(cx, 0, |context| wrap(&*element, context));
        assert_eq!(element.reflector().get_jsobject().get(), wrapper);
        // The unreflected object in the collector from the refused call is freed below, with the
        // rest: the thread ends with no object alive.
    });
}

/// A wrapper is found again from the DOM object, and the DOM object from a wrapper, through
/// the prototype id, for the interface or one it derives from.
#[test]
fn unwrap_finds_the_object_as_its_own_interface_or_an_ancestor() {
    on_a_thread_of_its_own(|cx| {
        let worlds = Worlds::new(cx, 2);
        let element = new_element("u");
        for world in 0..2 {
            let wrapper = worlds.run(cx, world, |context| wrap_object(&*element, context));
            let as_element = unwrap_dom::<Element>(&wrapper).expect("an element");
            let as_node = unwrap_dom::<Node>(&wrapper).expect("a node");
            assert!(as_element == element);
            assert!(ptr::eq(
                ptr::from_ref::<Node>(&as_node).cast::<u8>(),
                ptr::from_ref::<Element>(&element).cast::<u8>()
            ));
            assert!(
                unwrap_dom::<Document>(&wrapper).is_none(),
                "not a document: the prototype id says so"
            );
        }
        // A plain object is not a wrapper.
        let plain = worlds.run(cx, 0, |context| {
            context
                .eval(Source::from_bytes("({})"))
                .expect("an object")
                .as_object()
                .expect("an object")
        });
        assert!(unwrap_dom::<Node>(&plain).is_none());
        assert_eq!(wrapper_world(&plain), None);
    });
}

/// A world's prototype for an interface, not one for the base: an element's wrapper is made with
/// the element prototype, and a method of the node prototype is found on it.
#[test]
fn a_wrapper_has_the_prototype_of_its_interface_in_its_world() {
    on_a_thread_of_its_own(|cx| {
        let worlds = Worlds::new(cx, 2);
        for world in 0..2 {
            assert!(worlds.check(
                cx,
                world,
                "var e = createElement('x'); \
                 Object.getPrototypeOf(e) === ElementPrototype \
                 && typeof e.appendChild === 'function' \
                 && Object.getPrototypeOf(getDocument()) === NodePrototype"
            ));
        }
        // A world that has no prototype for an interface says so, and does not make a wrapper.
        let element = new_element("v");
        let refused = catch_unwind(AssertUnwindSafe(|| {
            worlds.run(cx, 1, |context| {
                set_world_prototype(context, ELEMENT_ID, &JsObject::with_null_proto());
                let table_has_it = js::dom::world_prototype(context, ELEMENT_ID).is_some();
                assert!(table_has_it);
                assert!(js::dom::world_prototype(context, BLOB_ID).is_none());
                // Not a world:
                let outside = catch_unwind(AssertUnwindSafe(|| {
                    let mut plain = Context::default();
                    wrap(&*element, &mut plain)
                }));
                assert!(outside.is_err(), "a realm that is not a world cannot wrap");
            });
        }));
        assert!(refused.is_ok());
    });
}

/// `MaybeUnreflectedDom::from_box` and `from_rc` move the value: what a pointer to the box
/// points at is not the object.
#[test]
fn from_box_and_from_rc_move_the_value_into_the_collector() {
    on_a_thread_of_its_own(|_| {
        // from_box: the prototype id is set, and the object is somewhere else.
        let boxed = Box::new(element_value("boxed"));
        let before = ptr::from_ref::<Element>(&boxed);
        let unreflected = MaybeUnreflectedDom::from_box(boxed);
        assert_ne!(unreflected.as_ptr(), before);
        assert_eq!(live(), 1);
        let root = unreflected.into_root();
        assert_eq!(root.reflector().proto_id(), ELEMENT_ID);
        assert_eq!(root.tag, "boxed");

        // from_rc: the only owner is moved out. The `Rc`'s memory is freed before the object is
        // allocated here, so the two addresses may coincide; only the value has to be right.
        let counted = Rc::new(element_value("rced"));
        let unreflected = MaybeUnreflectedDom::from_rc(counted);
        let rced = unreflected.into_root();
        assert_eq!(rced.reflector().proto_id(), ELEMENT_ID);
        assert_eq!(rced.tag, "rced");

        // A second owner makes it fail, as `Rc::get_mut` does in Servo.
        let shared = Rc::new(element_value("shared"));
        let other = Rc::clone(&shared);
        let refused = catch_unwind(AssertUnwindSafe(|| MaybeUnreflectedDom::from_rc(shared)));
        assert!(refused.is_err());
        drop(other);

        // A weak reference makes it fail too (the same rule).
        let weakly = Rc::new(element_value("weakly"));
        let weak = Rc::downgrade(&weakly);
        let refused = catch_unwind(AssertUnwindSafe(|| MaybeUnreflectedDom::from_rc(weakly)));
        assert!(refused.is_err());
        drop(weak);
        drop((root, rced));
    });
}

// --- Associated memory --------------------------------------------------------------------------

/// Raising the size to 20 MiB (more than the first threshold) makes the next allocation collect;
/// without it, it does not.
#[test]
fn raising_the_associated_memory_to_20_mib_makes_the_next_allocation_collect() {
    on_a_thread_of_its_own(|_| {
        // This test is about Boa's own rule, a threshold that the associated memory passes. In
        // the mode that collects at every allocation (`gc-stress`, issue 15) every allocation
        // collects and "no collection yet" cannot hold, so the test uses Boa's rule.
        collect_at_every_allocation(false);
        let blob = new_blob();
        assert_eq!(blob.reflector().proto_id(), BLOB_ID);
        let large = 20 * 1024 * 1024;

        // Without it, allocations do not collect.
        let before = control::collections();
        let small = new_element("small");
        assert_eq!(control::collections(), before, "no collection yet");
        assert_eq!(blob.reflector().rust_size(&*blob), 0);

        // With it, the next one does, once.
        blob.reflector().update_memory_size(&*blob, large);
        assert_eq!(blob.reflector().rust_size(&*blob), large);
        assert_eq!(external_memory::bytes(), large);
        assert_eq!(
            control::collections(),
            before,
            "raising the size collects nothing"
        );
        let next = new_element("next");
        assert_eq!(control::collections(), before + 1, "the next one collects");

        // The growth rule raises the threshold, so the one after does not.
        let after = new_element("after");
        assert_eq!(control::collections(), before + 1);

        // The same size again changes nothing; another size replaces it.
        blob.reflector().update_memory_size(&*blob, large);
        assert_eq!(external_memory::bytes(), large);
        blob.reflector().update_memory_size(&*blob, 4096);
        assert_eq!(external_memory::bytes(), 4096);

        drop((small, next, after));
    });
}

/// The bytes are given back by `drop_memory`, and by the reflector's `Drop` if that is not
/// called first.
#[test]
fn the_associated_memory_is_given_back() {
    on_a_thread_of_its_own(|_| {
        let large = 20 * 1024 * 1024;

        // By drop_memory, while the object is alive.
        let blob = new_blob();
        blob.reflector().update_memory_size(&*blob, large);
        assert_eq!(external_memory::bytes(), large);
        blob.reflector().drop_memory(&*blob);
        assert_eq!(external_memory::bytes(), 0);
        // Calling it again takes nothing more away.
        blob.reflector().drop_memory(&*blob);
        assert_eq!(external_memory::bytes(), 0);
        drop(blob);

        // By the reflector's Drop, when the collector frees the object.
        let blob = new_blob();
        blob.reflector().update_memory_size(&*blob, large);
        assert_eq!(external_memory::bytes(), large);
        drop(blob);
        force_collect();
        assert_eq!(
            external_memory::bytes(),
            0,
            "a DOM object that forgets drop_memory gives nothing away for good"
        );
    });
}

/// A reflected object counts its associated memory, and an object with none counts nothing.
#[test]
fn a_reflected_object_counts_its_associated_memory_and_a_plain_one_counts_nothing() {
    on_a_thread_of_its_own(|cx| {
        let worlds = Worlds::new(cx, 1);
        // SAFETY: the `Heap` is alive, and the handle is used while it is.
        let page_global = unsafe { worlds.globals[0].handle() };
        let element = reflect_dom_object(cx, Box::new(element_value("plain")), page_global);
        assert_eq!(external_memory::bytes(), 0);
        assert_eq!(element.reflector().rust_size(&*element), 0);
    });
}

/// `get_jsobject` and `world_document` on objects that have nothing: null, and `None`.
// The closures name the type of the document; the function takes the context by a generic.
#[expect(clippy::redundant_closure)]
#[test]
fn a_world_without_a_document_has_none() {
    on_a_thread_of_its_own(|cx| {
        let worlds = Worlds::new(cx, 1);
        let blob = new_blob();
        // Blob is not a document, and the world's is not a blob.
        assert!(
            worlds
                .run(cx, 0, |context| world_document::<Blob>(context))
                .is_none()
        );
        let document = worlds
            .run(cx, 0, |context| world_document::<Document>(context))
            .expect("the document of the world");
        assert!(document == worlds.document);
        assert!(blob.reflector().get_jsobject().get().is_null());
    });
}

/// `Error.isError` is true for an object of an interface whose base is `Error` (`[ExceptionClass]`,
/// and what inherits from it) and for no other (`DOMException`, Web IDL).
#[test]
fn an_object_of_an_exception_interface_is_an_error() {
    on_a_thread_of_its_own(|cx| {
        let worlds = Worlds::new(cx, 1);
        {
            let global = NonNull::new(worlds.globals[0].get()).expect("a global");
            let mut realm = AutoRealm::new(cx, global);
            let global_object = js::interop::context(&mut realm).global_object();
            // A `Blob` of the model stands in for the exception: no world has a prototype for it yet.
            let spec = InterfaceSpec {
                name: "DOMException",
                prototype_id: BLOB_ID,
                constructor_id: None,
                parent_prototype: None,
                base: PrototypeBase::Error,
                parent_interface: None,
                members: &[],
                static_members: &[],
                constants: &[],
                has_interface_object: true,
                length: 0,
                constructor: None,
                factory_functions: &[],
            };
            create_interface(&mut realm, &global_object, &spec);
        }
        let blob = new_blob();
        worlds.run(cx, 0, |context| {
            let wrapper = wrap_object(&*blob, context);
            context
                .register_global_property(js_string!("failure"), wrapper, Attribute::all())
                .expect("a new name");
        });
        assert!(worlds.check(cx, 0, "Error.isError(failure)"));
        assert!(worlds.check(
            cx,
            0,
            "!Error.isError(getDocument()) && !Error.isError(DOMException.prototype) \
             && !Error.isError({ __proto__: failure })"
        ));
    });
}

// --- What is handed to script is of its world (debug builds) -----------------------------------

/// Lets a native function of world `to` return, or throw, `value`, and gives the message of the panic if it stopped.
#[cfg(debug_assertions)]
fn hand_over(
    worlds: &Worlds,
    cx: &mut JSContext,
    to: usize,
    value: &JsValue,
    throws: bool,
) -> Option<String> {
    let result = worlds.run(cx, to, |context| {
        native_call(context, |cx| {
            let rooted = Arguments::new(cx, std::slice::from_ref(value), 1).expect("one value");
            if throws {
                // SAFETY: `rooted` holds the value.
                unsafe {
                    JS_SetPendingException(cx, rooted.get(0), ExceptionStackBehavior::Capture);
                }
                JsValue::undefined()
            } else {
                value_for_script(cx, rooted.get(0))
            }
        })
    });
    let stopped = catch_unwind(AssertUnwindSafe(js::panic::maybe_resume_unwind)).err();
    // A function that stopped gives its script an error, and never the value.
    assert_eq!(result.is_err(), throws || stopped.is_some());
    stopped.map(|payload| *payload.downcast::<String>().expect("a message"))
}

/// A wrapper and a function of each world, and two values that no world can be told of.
#[cfg(debug_assertions)]
#[test]
fn a_native_function_hands_no_wrapper_and_no_function_to_another_world() {
    on_a_thread_of_its_own(|cx| {
        let worlds = Worlds::new(cx, 3);
        for from in 0..3 {
            let wrapper = JsValue::from(worlds.document_wrapper(cx, from));
            let function = worlds.run(cx, from, |context| {
                context
                    .eval(Source::from_bytes("(() => {})"))
                    .expect("a function")
            });
            let plain = worlds.run(cx, from, |context| {
                context.eval(Source::from_bytes("({})")).expect("an object")
            });
            for to in 0..3 {
                for (throws, what) in [
                    (false, "the value of a native function"),
                    (true, "what a native function throws"),
                ] {
                    let expected = (from != to)
                        .then(|| format!("{what} is of world {from} and is handed to world {to}"));
                    for value in [&wrapper, &function] {
                        assert_eq!(hand_over(&worlds, cx, to, value, throws), expected);
                    }
                    for value in [&plain, &JsValue::from(1)] {
                        assert_eq!(hand_over(&worlds, cx, to, value, throws), None);
                    }
                }
            }
        }
    });
}
