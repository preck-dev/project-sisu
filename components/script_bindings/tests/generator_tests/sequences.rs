// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Sequences, records, `object` and `any` on Boa (issue 15 of `docs/design/boa-swap/milestone-3.md`).
//!
//! The conversions are the library's (`js::conversions` for a sequence, `script_bindings::record` for a record).
//! The interface that takes and gives them is written by hand, in the text that the Boa back end writes for it
//! (the golden `TestSequencesBinding.rs`), with `D::X` written `X`.
//!
//! ```webidl
//! interface TestSequences {
//!   [Cached, Pure] readonly attribute sequence<DOMString> names;
//!   sequence<long> sizes(sequence<DOMString> names);
//!   record<DOMString, long> counts(record<DOMString, DOMString> input);
//!   object? describe(any value);
//!   sequence<any> echo(sequence<any> values);
//!   undefined keep(sequence<object> things);
//!   any continue(optional any key);
//!   unsigned long adopt(Node... nodes);
//!   unsigned long gather(sequence<Node> nodes);
//! };
//! ```
//!
//! `names` is not written by hand here: no test of this file reads it. The back end writes it as an ordinary
//! attribute (`[Cached]` needs no slot on Boa, issue 13; the golden has it).
//!
//! Every test runs on a thread of its own that ends in order and fails if a DOM object is still alive, with or
//! without `gc-stress`.

#![allow(
    non_snake_case,
    unused_variables,
    clippy::let_unit_value,
    clippy::needless_return,
    clippy::unnecessary_cast,
    clippy::vec_box
)]

use dom_struct::dom_struct;
use js::conversions::{ConversionResult, FromJSValConvertible, ToJSValConvertible};
use js::dom::interface::{
    Attributes, Context, Function, JsResult, JsValue, Member, NativeFn, prototype_object,
};
use js::dom::testing::collect;
use js::dom::{set_world_prototype, wrap_object};
use js::error::throw_type_error;
use js::gc::RootedVec;
use js::interop::object_to_pointer;
use js::jsapi::{Heap, JSObject, Value};
use js::jsval::{Int32Value, JSVal};
use js::rust::{CustomAutoRooterGuard, HandleValue, MutableHandle};
use js::{auto_root, rooted, rooted_vec};
use script_bindings::cell::DomRefCell;
use script_bindings::conversions::{StringificationBehavior, native_from_handlevalue};
use script_bindings::domstring::DOMString;
use script_bindings::record::Record;
use script_bindings::root::{Dom, DomRoot, DomSlice, MaybeUnreflectedDom};
use script_bindings::utils::generic_method;

use crate::dom::types::{Element, EventTarget, Node};
use crate::harness::Page;
use crate::{ID, Reflector, with_page};

// --- The interface -------------------------------------------------------------------------------

/// The DOM struct, which keeps the objects that `keep` was given last, each in a `Heap` of a field that the
/// collector traces.
#[dom_struct]
struct TestSequences {
    reflector_: Reflector,
    #[ignore_malloc_size_of = "a test struct"]
    kept: DomRefCell<Vec<Box<Heap<*mut JSObject>>>>,
    /// The nodes that `adopt` was given last.
    nodes: DomRefCell<Vec<Dom<Node>>>,
}

script_bindings::bridge!(unsafe TestSequences);

fn length(string: &DOMString) -> i32 {
    string.str().encode_utf16().count() as i32
}

/// What the `…Methods` trait is.
impl TestSequences {
    /// The length of each name, in UTF-16 code units.
    fn Sizes(&self, names: Vec<DOMString>) -> Vec<i32> {
        names.iter().map(length).collect()
    }

    /// The length of each value, under its key and in the order of the input.
    fn Counts(&self, input: Record<DOMString, DOMString>) -> Record<DOMString, i32> {
        let mut counts = Record::new();
        for (key, value) in input.iter() {
            counts.insert(key.clone(), length(value));
        }
        counts
    }

    /// The value itself if it is an object; the object that `keep` was given at that place if it is an
    /// integer; `null` for anything else.
    fn Describe(&self, value: HandleValue, mut rval: MutableHandle<*mut JSObject>) {
        if value.is_object() {
            rval.set(value.to_object());
        } else if value.is_int32() {
            let kept = self.kept.borrow();
            let object = kept.get(value.to_int32() as usize);
            rval.set(object.map_or(std::ptr::null_mut(), |object| object.get()));
        }
    }

    /// The values that it was given, in the same order. It collects first, as a method that allocates may:
    /// from here on the rooter of the glue (`auto_root!`) is all that holds a value that script let go of.
    fn Echo(
        &self,
        values: CustomAutoRooterGuard<Vec<JSVal>>,
        rval: &mut RootedVec<Box<Heap<Value>>>,
    ) {
        collect();
        for value in values.iter() {
            rval.push(Heap::boxed(*value));
        }
    }

    /// Keeps the objects in a field. It collects first, as `Echo` does.
    fn Keep(&self, things: CustomAutoRooterGuard<Vec<*mut JSObject>>) {
        collect();
        *self.kept.borrow_mut() = things.iter().map(|thing| Heap::boxed(*thing)).collect();
    }

    /// The key that it was given; with none, how many objects `keep` holds.
    fn Continue(&self, key: HandleValue, mut rval: MutableHandle<Value>) {
        if key.is_undefined() {
            rval.set(Int32Value(self.kept.borrow().len() as i32));
        } else {
            rval.set(key.get());
        }
    }

    /// Keeps handles to the nodes in a field, and says how many there are.
    fn Adopt(&self, nodes: &[&Node]) -> u32 {
        *self.nodes.borrow_mut() = nodes.iter().map(|node| Dom::from_ref(*node)).collect();
        nodes.len() as u32
    }

    /// How many of the nodes are among those that `adopt` was given last.
    fn Gather(&self, nodes: Vec<DomRoot<Node>>) -> u32 {
        let adopted = self.nodes.borrow();
        nodes
            .iter()
            .filter(|node| adopted.iter().any(|kept| std::ptr::eq(&**kept, &***node)))
            .count() as u32
    }
}

// --- The native functions: the text that the generator writes ---------------------------------

fn sizes(this: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    generic_method::<TestSequences>(this, args, context, 1, |cx, this, args, rval| {
        let argc = args.argc();
        if argc < 1 {
            throw_type_error(cx, c"Not enough arguments to \"TestSequences.sizes\".");
            return false;
        }
        let arg0: Vec<DOMString> = match FromJSValConvertible::from_jsval(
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
        };
        let result: Vec<i32> = this.Sizes(arg0);

        (result).to_jsval(cx, rval);
        return true;
    })
}

fn counts(this: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    generic_method::<TestSequences>(this, args, context, 1, |cx, this, args, rval| {
        let argc = args.argc();
        if argc < 1 {
            throw_type_error(cx, c"Not enough arguments to \"TestSequences.counts\".");
            return false;
        }
        let arg0: Record<DOMString, DOMString> = match FromJSValConvertible::from_jsval(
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
        };
        let result: Record<DOMString, i32> = this.Counts(arg0);

        (result).to_jsval(cx, rval);
        return true;
    })
}

fn describe(this: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    generic_method::<TestSequences>(this, args, context, 1, |cx, this, args, rval| {
        let argc = args.argc();
        if argc < 1 {
            throw_type_error(cx, c"Not enough arguments to \"TestSequences.describe\".");
            return false;
        }
        let arg0: HandleValue = args.get(0);
        rooted!(&in(cx) let mut retval: *mut JSObject);
        let result: () = this.Describe(arg0, retval.handle_mut());

        (retval).to_jsval(cx, rval);
        return true;
    })
}

fn echo(this: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    generic_method::<TestSequences>(this, args, context, 1, |cx, this, args, rval| {
        let argc = args.argc();
        if argc < 1 {
            throw_type_error(cx, c"Not enough arguments to \"TestSequences.echo\".");
            return false;
        }
        let arg0: Vec<JSVal> = match FromJSValConvertible::from_jsval(cx, args.get(0), ()) {
            Ok(ConversionResult::Success(value)) => value,
            Ok(ConversionResult::Failure(error)) => {
                throw_type_error(cx, error.as_ref());
                return false;
            },
            _ => {
                return false;
            },
        };
        auto_root!(&in(cx) let arg0 = arg0);
        rooted_vec!(let mut retval);
        let result: () = this.Echo(arg0, &mut retval);

        (retval).to_jsval(cx, rval);
        return true;
    })
}

fn keep(this: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    generic_method::<TestSequences>(this, args, context, 1, |cx, this, args, rval| {
        let argc = args.argc();
        if argc < 1 {
            throw_type_error(cx, c"Not enough arguments to \"TestSequences.keep\".");
            return false;
        }
        let arg0: Vec<*mut JSObject> = match FromJSValConvertible::from_jsval(cx, args.get(0), ()) {
            Ok(ConversionResult::Success(value)) => value,
            Ok(ConversionResult::Failure(error)) => {
                throw_type_error(cx, error.as_ref());
                return false;
            },
            _ => {
                return false;
            },
        };
        auto_root!(&in(cx) let arg0 = arg0);
        let result: () = this.Keep(arg0);

        (result).to_jsval(cx, rval);
        return true;
    })
}

/// An operation whose name is a keyword of Rust: the function is `continue_`, as SpiderMonkey's is.
fn continue_(this: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    generic_method::<TestSequences>(this, args, context, 1, |cx, this, args, rval| {
        let argc = args.argc();
        let arg0: HandleValue = if args.get(0).is_undefined() {
            HandleValue::undefined()
        } else {
            args.get(0)
        };
        rooted!(&in(cx) let mut retval: JSVal);
        let result: () = this.Continue(arg0, retval.handle_mut());

        (retval).to_jsval(cx, rval);
        return true;
    })
}

fn adopt(this: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    generic_method::<TestSequences>(this, args, context, args.len(), |cx, this, args, rval| {
        let argc = args.argc();
        rooted_vec!(let mut arg0);
        if argc > 0 {
            arg0.reserve(argc as usize);
            for variadicArg in 0..argc {
                let slot: *const Node = if args.get(variadicArg).get().is_object() {
                    match native_from_handlevalue(cx, args.get(variadicArg)) {
                        Ok(val) => val,
                        Err(()) => {
                            throw_type_error(cx, c"value does not implement interface Node.");
                            return false;
                        },
                    }
                } else {
                    throw_type_error(cx, c"Value is not an object.");
                    return false;
                };
                arg0.push(Dom::from_ref(unsafe { &*slot }));
            }
        }
        let result: u32 = this.Adopt(&arg0.as_ref_slice());

        (result).to_jsval(cx, rval);
        return true;
    })
}

fn gather(this: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    generic_method::<TestSequences>(this, args, context, 1, |cx, this, args, rval| {
        let argc = args.argc();
        if argc < 1 {
            throw_type_error(cx, c"Not enough arguments to \"TestSequences.gather\".");
            return false;
        }
        let arg0: Vec<DomRoot<Node>> = match FromJSValConvertible::from_jsval(cx, args.get(0), ()) {
            Ok(ConversionResult::Success(value)) => value,
            Ok(ConversionResult::Failure(error)) => {
                throw_type_error(cx, error.as_ref());
                return false;
            },
            _ => {
                return false;
            },
        };
        let result: u32 = this.Gather(arg0);

        (result).to_jsval(cx, rval);
        return true;
    })
}

const fn operation(name: &'static str, function: NativeFn) -> Member {
    Member {
        name,
        length: 1,
        function: Function::Method(function),
        attributes: Attributes::OPERATION,
        condition: None,
    }
}

const MEMBERS: &[Member] = &[
    operation("sizes", sizes),
    operation("counts", counts),
    operation("describe", describe),
    operation("echo", echo),
    operation("keep", keep),
    Member {
        name: "continue",
        length: 0,
        function: Function::Method(continue_),
        attributes: Attributes::OPERATION,
        condition: None,
    },
    Member {
        name: "adopt",
        length: 0,
        function: Function::Method(adopt),
        attributes: Attributes::OPERATION,
        condition: None,
    },
    operation("gather", gather),
];

// --- The page ------------------------------------------------------------------------------------

/// The page with an object of the interface as `seqs`, two nodes (`node`, and `element`, which is an `Element`)
/// and an `EventTarget` that is not a node (`target`).
fn with_the_interface(test: impl FnOnce(&mut Page<'_>) + Send + 'static) {
    with_page(|page| {
        let global = page.global_object();
        let (roots, objects) = page.in_the_realm(|realm| {
            for (id, members) in [
                (ID::TestSequences, MEMBERS),
                (ID::EventTarget, &[][..]),
                (ID::Node, &[][..]),
                (ID::Element, &[][..]),
            ] {
                let prototype = prototype_object(realm, &global, None, members);
                set_world_prototype(realm, id as u16, &prototype);
            }
            let object = MaybeUnreflectedDom::from_box(Box::new(TestSequences {
                reflector_: Reflector::new(),
                kept: DomRefCell::new(Vec::new()),
                nodes: DomRefCell::new(Vec::new()),
            }))
            .into_root();
            let target =
                MaybeUnreflectedDom::from_box(Box::new(EventTarget::for_a_test())).into_root();
            let node = MaybeUnreflectedDom::from_box(Box::new(Node::for_a_test())).into_root();
            let element =
                MaybeUnreflectedDom::from_box(Box::new(Element::for_a_test())).into_root();
            let objects = [
                ("seqs", wrap_object(&*object, realm)),
                ("target", wrap_object(&*target, realm)),
                ("node", wrap_object(&*node, realm)),
                ("element", wrap_object(&*element, realm)),
            ]
            .map(|(name, wrapper)| (name, object_to_pointer(realm, &wrapper)));
            ((object, target, node, element), objects)
        });
        for (name, object) in objects {
            page.define_object(name, object);
        }
        drop(roots);
        test(page);
    });
}

/// Whether `code` throws a `TypeError` with `message`.
#[track_caller]
fn type_error(page: &mut Page<'_>, message: &str, code: &str) {
    page.check(&format!(
        "try {{ {code}; }} catch (e) {{
            return e instanceof TypeError && e.message === {message:?};
        }}
        return false;"
    ));
}

// --- Sequences -----------------------------------------------------------------------------------

#[test]
fn a_sequence_is_read_from_any_iterable_in_the_order_of_its_iterator() {
    with_the_interface(|page| {
        page.check("return seqs.sizes(['a', 'bcd', '']).join() === '1,3,0';");
        page.check("return seqs.sizes([]).length === 0;");
        // Not only an array: whatever has a `Symbol.iterator` method.
        page.check("return seqs.sizes(new Set(['xy', 'z'])).join() === '2,1';");
        page.check(
            "function* names() { yield 'one'; yield 'three'; }
            return seqs.sizes(names()).join() === '3,5';",
        );
        // An array is read through its iterator too, and not by its indices: script can see that.
        page.check(
            "const array = ['a', 'bb'];
            array[Symbol.iterator] = function* () { yield 'ccc'; };
            return seqs.sizes(array).join() === '3';",
        );
        // Each value is converted when the iterator gives it, before the next one is asked for.
        page.check(
            "const log = [];
            const item = name => ({ toString() { log.push('convert ' + name); return name; } });
            const iterable = { [Symbol.iterator]() {
                let i = 0;
                return { next() {
                    log.push('next');
                    i++;
                    return i > 2 ? { done: true } : { value: item('v' + i), done: false };
                } };
            } };
            return seqs.sizes(iterable).join() === '2,2' &&
                log.join() === 'next,convert v1,next,convert v2,next';",
        );
        // The iterator's `next` is read once, when the iterator is made; `value` is not read once `done` is
        // true, and `done` is anything that is true.
        page.check(
            "const log = [];
            const iterator = { get next() {
                log.push('read next');
                let i = 0;
                return () => i++ < 2 ?
                    { value: 'x', done: 0 } :
                    { done: 1, get value() { log.push('read value'); return 'y'; } };
            } };
            return seqs.sizes({ [Symbol.iterator]() { return iterator; } }).join() === '1,1' &&
                log.join() === 'read next';",
        );
        // The method is called with the value as `this`, and with no arguments.
        page.check(
            "let seen;
            const iterable = { [Symbol.iterator]() { seen = [this, arguments.length]; return [][Symbol.iterator](); } };
            seqs.sizes(iterable);
            return seen[0] === iterable && seen[1] === 0;",
        );
    });
}

#[test]
fn a_value_that_cannot_be_iterated_is_a_type_error() {
    with_the_interface(|page| {
        // A sequence is an object: a string is not one, though it is iterable.
        for value in ["5", "'text'", "true", "null", "undefined"] {
            type_error(
                page,
                "Value is not an object",
                &format!("seqs.sizes({value})"),
            );
        }
        // An object with no `Symbol.iterator` method (`undefined`, or `null`, as the standard's `GetMethod`).
        for value in [
            "{}",
            "{ [Symbol.iterator]: undefined }",
            "{ [Symbol.iterator]: null }",
            "() => 1",
        ] {
            type_error(
                page,
                "Value is not iterable",
                &format!("seqs.sizes({value})"),
            );
        }
        // A method that is not a function, an iterator that is not an object, a `next` that is not a function
        // and a result that is not an object.
        for value in [
            "{ [Symbol.iterator]: 5 }",
            "{ [Symbol.iterator]() { return 5; } }",
            "{ [Symbol.iterator]() { return {}; } }",
            "{ [Symbol.iterator]() { return { next: 5 }; } }",
            "{ [Symbol.iterator]() { return { next() { return 5; } }; } }",
        ] {
            assert!(
                page.throws("TypeError", &format!("seqs.sizes({value});")),
                "{value}"
            );
        }
        // Too few arguments.
        type_error(
            page,
            "Not enough arguments to \"TestSequences.sizes\".",
            "seqs.sizes()",
        );
    });
}

#[test]
fn what_the_iterator_or_the_conversion_of_an_item_throws_is_what_script_sees() {
    with_the_interface(|page| {
        for value in [
            "{ get [Symbol.iterator]() { throw new RangeError('no method'); } }",
            "{ [Symbol.iterator]() { throw new RangeError('no iterator'); } }",
            "{ [Symbol.iterator]() { return { get next() { throw new RangeError('no next'); } }; } }",
            "{ [Symbol.iterator]() { return { next() { throw new RangeError('no step'); } }; } }",
            "{ [Symbol.iterator]() { return { next() { return { get done() { throw new RangeError(); } }; } }; } }",
            "{ [Symbol.iterator]() { return { next() { return { get value() { throw new RangeError(); } }; } }; } }",
            "[{ toString() { throw new RangeError('no string'); } }]",
        ] {
            assert!(
                page.throws("RangeError", &format!("seqs.sizes({value});")),
                "{value}"
            );
        }
        // An item that does not convert stops the loop there: the items after it are not asked for. The
        // iterator's `return` is not called, as `mozjs` has it (WebIDL's steps do not close the iterator).
        page.check(
            "const log = [];
            const iterable = { [Symbol.iterator]() {
                let i = 0;
                return {
                    next() { log.push('next'); return { value: i++ === 1 ? Symbol('no') : 'x', done: false }; },
                    return() { log.push('return'); return {}; },
                };
            } };
            try { seqs.sizes(iterable); } catch (e) {
                return e instanceof TypeError && log.join() === 'next,next';
            }
            return false;",
        );
    });
}

#[test]
fn a_sequence_is_written_as_a_new_array_of_the_realm() {
    with_the_interface(|page| {
        page.check(
            "const sizes = seqs.sizes(['a', 'bb']);
            const first = Object.getOwnPropertyDescriptor(sizes, '0');
            return Array.isArray(sizes) && Object.getPrototypeOf(sizes) === Array.prototype &&
                sizes.length === 2 && Object.keys(sizes).join() === '0,1' &&
                first.value === 1 && first.writable && first.enumerable && first.configurable &&
                seqs.sizes(['a']) !== seqs.sizes(['a']);",
        );
        // The items are defined on the array: a setter that script put on `Array.prototype` does not run.
        page.check(
            "let hit = false;
            Object.defineProperty(Array.prototype, '0', { set(value) { hit = true; }, configurable: true });
            try {
                const sizes = seqs.sizes(['abc']);
                return !hit && sizes[0] === 3 && Object.hasOwn(sizes, '0');
            } finally {
                delete Array.prototype[0];
            }",
        );
        // Nor is what script made of `Array` or of `Array.prototype.push` asked.
        page.check(
            "const push = Array.prototype.push;
            Array.prototype.push = () => { throw new Error('not called'); };
            try {
                return seqs.sizes(['abcd', 'e']).join() === '4,1';
            } finally {
                Array.prototype.push = push;
            }",
        );
    });
}

// --- Records -------------------------------------------------------------------------------------

#[test]
fn a_record_is_read_from_the_own_enumerable_keys_of_an_object_in_the_order_of_the_standard() {
    with_the_interface(|page| {
        // The keys that are array indices come first, in ascending order, and then the strings in the order in
        // which they were made. A property that is not enumerable and an inherited one are not members.
        page.check(
            "const input = Object.create({ inherited: 'i' });
            Object.assign(input, { b: 'xx', a: 'y', 2: 'zzz', 1: '' });
            Object.defineProperty(input, 'hidden', { value: 'h', enumerable: false });
            const counts = seqs.counts(input);
            return Object.keys(counts).join() === '1,2,b,a' &&
                counts[1] === 0 && counts[2] === 3 && counts.b === 2 && counts.a === 1;",
        );
        // An index above 2^31 is a key like any other index (the stand-in keeps it as a string, as
        // SpiderMonkey does), and 2^32 - 1 is not an index but a string.
        page.check(
            "const counts = seqs.counts({ 4294967295: 'string', 2147483648: 'big', 4294967294: 'last', 7: 'small' });
            return Object.keys(counts).join() === '7,2147483648,4294967294,4294967295' &&
                counts[2147483648] === 3 && counts[4294967294] === 4 && counts[4294967295] === 6;",
        );
        // A value is read with `Get`, so a getter runs, and each value is converted when it is read.
        page.check(
            "const log = [];
            const value = name => ({ toString() { log.push('convert ' + name); return name; } });
            const counts = seqs.counts({
                get a() { log.push('get a'); return value('one'); },
                get b() { log.push('get b'); return value('three'); },
            });
            return counts.a === 3 && counts.b === 5 && log.join() === 'get a,convert one,get b,convert three';",
        );
        // What a proxy is asked, in order: its keys, and then for each key its descriptor and its value.
        page.check(
            "const log = [];
            const proxy = new Proxy({ a: 'x', b: 'yy' }, {
                ownKeys(target) { log.push('keys'); return Reflect.ownKeys(target); },
                getOwnPropertyDescriptor(target, key) {
                    log.push('descriptor ' + String(key));
                    return Reflect.getOwnPropertyDescriptor(target, key);
                },
                get(target, key) { log.push('get ' + String(key)); return target[key]; },
            });
            const counts = seqs.counts(proxy);
            return counts.a === 1 && counts.b === 2 &&
                log.join() === 'keys,descriptor a,get a,descriptor b,get b';",
        );
        // An array is an object too: its indices are the keys, and `length` is not enumerable.
        page.check("return Object.keys(seqs.counts(['a', 'bb'])).join() === '0,1';");
    });
}

#[test]
fn a_key_or_a_value_of_a_record_that_does_not_convert_is_an_error() {
    with_the_interface(|page| {
        for value in ["5", "'text'", "true", "null", "undefined"] {
            type_error(
                page,
                "Record value was not an object",
                &format!("seqs.counts({value})"),
            );
        }
        // A key that is a symbol is no string: one that script made, and a well-known one.
        for value in [
            "{ [Symbol('key')]: 'v' }",
            "{ a: 'v', [Symbol.iterator]: 'v' }",
        ] {
            assert!(
                page.throws("TypeError", &format!("seqs.counts({value});")),
                "{value}"
            );
        }
        // A symbol that is not enumerable is not a member, like any other property that is not.
        page.check(
            "const input = Object.defineProperty({ a: 'v' }, Symbol('hidden'), { value: 'h', enumerable: false });
            return Object.keys(seqs.counts(input)).join() === 'a';",
        );
        // What reading or converting a value throws is what script sees, and so is what a proxy's trap throws.
        for value in [
            "{ get a() { throw new RangeError('no value'); } }",
            "{ a: { toString() { throw new RangeError('no string'); } } }",
            "new Proxy({}, { ownKeys() { throw new RangeError('no keys'); } })",
            "new Proxy({ a: 'v' }, { getOwnPropertyDescriptor() { throw new RangeError('no descriptor'); } })",
        ] {
            assert!(
                page.throws("RangeError", &format!("seqs.counts({value});")),
                "{value}"
            );
        }
    });
}

#[test]
fn a_record_is_written_as_an_object_with_a_data_property_for_each_key() {
    with_the_interface(|page| {
        page.check(
            "const counts = seqs.counts({ b: 'xx', a: 'y' });
            const b = Object.getOwnPropertyDescriptor(counts, 'b');
            return Object.getPrototypeOf(counts) === Object.prototype && !Array.isArray(counts) &&
                Object.keys(counts).join() === 'b,a' &&
                b.value === 2 && b.writable && b.enumerable && b.configurable &&
                seqs.counts({}) !== seqs.counts({}) && Object.keys(seqs.counts({})).length === 0;",
        );
        // A key is defined on the object, whatever its name: `__proto__` is a property like any other, and a
        // setter that script put on `Object.prototype` does not run.
        page.check(
            "let hit = false;
            Object.defineProperty(Object.prototype, 'trap', { set(value) { hit = true; }, configurable: true });
            try {
                const counts = seqs.counts({ ['__proto__']: 'abc', trap: 'de' });
                return !hit && Object.getPrototypeOf(counts) === Object.prototype &&
                    Object.hasOwn(counts, '__proto__') && counts['__proto__'] === 3 &&
                    Object.hasOwn(counts, 'trap') && counts.trap === 2;
            } finally {
                delete Object.prototype.trap;
            }",
        );
    });
}

// --- `object` and `any` --------------------------------------------------------------------------

#[test]
fn any_is_given_as_a_handle_and_object_is_returned_through_a_rooted_slot() {
    with_the_interface(|page| {
        page.check(
            "const object = { tag: 'same' };
            const f = () => 1;
            return seqs.describe(object) === object && seqs.describe(f) === f && seqs.describe(seqs) === seqs;",
        );
        // `object?`: a method that leaves the slot as it was returns `null`.
        for value in ["'text'", "1.5", "true", "null", "undefined", "100"] {
            page.check(&format!("return seqs.describe({value}) === null;"));
        }
        type_error(
            page,
            "Not enough arguments to \"TestSequences.describe\".",
            "seqs.describe()",
        );
    });
}

#[test]
fn an_operation_named_with_a_keyword_of_rust_takes_an_optional_any_and_returns_any() {
    with_the_interface(|page| {
        page.check(
            "const object = {};
            return seqs.continue(object) === object && seqs.continue('key') === 'key' &&
                seqs.continue(null) === null && seqs.continue(2.5) === 2.5;",
        );
        // A missing argument and `undefined` are the same: no key.
        page.check(
            "seqs.keep([{}, {}]);
            return seqs.continue() === 2 && seqs.continue(undefined) === 2;",
        );
        // The property has the name of the operation, whatever the Rust function is called.
        page.check("return seqs.continue.name === 'continue' && seqs.continue.length === 0;");
        // An object that only the call holds comes back.
        page.check("return seqs.continue({ tag: 'fresh' }).tag === 'fresh';");
    });
}

#[test]
fn a_variadic_argument_and_a_sequence_of_an_interface_are_rows_of_dom_objects() {
    with_the_interface(|page| {
        // The variadic argument: a rooted vector of handles, which the method reads as a row of references.
        // An `Element` is a `Node`, by its prototype id.
        page.check("return seqs.adopt() === 0 && seqs.adopt(node) === 1 && seqs.adopt(node, element, node) === 3;");
        page.check("return seqs.adopt.length === 0 && seqs.gather.length === 1;");
        // The sequence: a vector of roots, read from any iterable. The DOM object behind each wrapper is the
        // one that `adopt` kept a handle to.
        page.check(
            "seqs.adopt(element);
            return seqs.gather([element]) === 1 && seqs.gather([node]) === 0 &&
                seqs.gather(new Set([node, element])) === 1 && seqs.gather([]) === 0;",
        );
        // An argument that is not a node, as an object and as another value.
        type_error(
            page,
            "value does not implement interface Node.",
            "seqs.adopt(node, target)",
        );
        type_error(
            page,
            "value does not implement interface Node.",
            "seqs.adopt({})",
        );
        type_error(page, "Value is not an object.", "seqs.adopt(node, 5)");
        type_error(page, "Value is not an object.", "seqs.adopt(null)");
        assert!(page.throws("TypeError", "seqs.gather([node, target]);"));
        assert!(page.throws("TypeError", "seqs.gather([5]);"));
        type_error(page, "Value is not iterable", "seqs.gather(node)");
        // A failed call left what was adopted as it was.
        page.check("return seqs.gather([element]) === 1;");
        // The handles stay in the field of the DOM object to the end of the test. The thread ends with no DOM
        // object alive only if the collector is told of them: a handle that is not reported is a root.
        page.check(
            "seqs.adopt(node, element);
            const kept = [node, element];
            delete globalThis.node;
            delete globalThis.element;
            for (let i = 0; i < 1000; i++) { ({ garbage: [i] }); }
            return seqs.gather(kept) === 2;",
        );
    });
}

#[test]
fn a_sequence_of_any_is_rooted_for_the_call_and_given_back_through_a_rooted_vector() {
    with_the_interface(|page| {
        page.check(
            "const object = {};
            const back = seqs.echo([1, 'two', null, undefined, true, 2.5, object, [3]]);
            return Array.isArray(back) && back.length === 8 && back[0] === 1 && back[1] === 'two' &&
                back[2] === null && back[3] === undefined && back[4] === true && back[5] === 2.5 &&
                back[6] === object && Array.isArray(back[7]) && back[7][0] === 3;",
        );
        page.check("return seqs.echo([]).length === 0;");
        // Values that nothing but the conversion holds: the iterator makes each one, with garbage in between
        // (under `gc-stress` every allocation collects). The first is still there when the last is converted,
        // and all of them when the method and the conversion of its result have run.
        page.check(
            "function* fresh() {
                for (let i = 0; i < 20; i++) {
                    ({ garbage: [i, 'garbage ' + i] });
                    yield { index: i, text: 'item ' + i };
                }
            }
            const back = seqs.echo(fresh());
            return back.length === 20 && back.every((item, i) => item.index === i && item.text === 'item ' + i);",
        );
        // The same for strings that only the iterator made.
        page.check(
            "function* fresh() { for (let i = 0; i < 20; i++) { yield 'text ' + i + ' ' + 'x'.repeat(i); } }
            const back = seqs.echo(fresh());
            return back.length === 20 && back.every((text, i) => text === 'text ' + i + ' ' + 'x'.repeat(i));",
        );
        // A symbol and a big integer come back as they were given.
        page.check(
            "const symbol = Symbol('s');
            const back = seqs.echo([symbol, 10n ** 30n]);
            return back.length === 2 && back[0] === symbol && back[1] === 10n ** 30n;",
        );
    });
}

#[test]
fn a_sequence_of_objects_is_rooted_for_the_call_and_kept_by_the_dom_object_that_takes_it() {
    with_the_interface(|page| {
        // The objects are kept by the DOM object alone, in a field that the collector traces.
        page.check(
            "function* fresh() { yield { tag: 'first' }; ({ garbage: [] }); yield { tag: 'second' }; }
            seqs.keep(fresh());
            return true;",
        );
        page.check(
            "for (let i = 0; i < 1000; i++) { ({ garbage: [i] }); }
            return seqs.describe(0).tag === 'first' && seqs.describe(1).tag === 'second' &&
                seqs.describe(2) === null;",
        );
        // An item that is not an object is a `TypeError`, and the objects that were kept stay.
        for value in ["[{}, 5]", "[null]", "['text']"] {
            type_error(
                page,
                "value is not an object",
                &format!("seqs.keep({value})"),
            );
        }
        page.check("return seqs.describe(0).tag === 'first';");
        // A cycle: the DOM object keeps its own wrapper. The thread ends with no DOM object alive only if the
        // collector is told of the field (a `Heap` that is not reported is a root, and keeps the cycle for ever).
        page.check("seqs.keep([seqs, { holder: seqs }]); return seqs.describe(0) === seqs;");
    });
}
