// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Unions on Boa (issue 15 of `docs/design/boa-swap/milestone-3.md`): a test for each rule by which the
//! conversion of a union tells its members apart (<https://webidl.spec.whatwg.org/#js-union>, as
//! `CGUnionConversionStruct` writes it).
//!
//! The unions with no interface among their members are the generated ones (`GenericUnionTypes.rs` of the set,
//! from `TestUnionRules.webidl` and `TestUnions.webidl`): the crate compiles them, and a test converts a value
//! that script made with `from_jsval`, and a Rust value with `to_jsval`.
//!
//! | rule | union |
//! | --- | --- |
//! | an object that is iterable is the sequence | `(sequence<long> or DOMString)` |
//! | an iterable object is the sequence, another the record | `(sequence<DOMString> or record<DOMString, DOMString>)` |
//! | an object, `null` and `undefined` are the dictionary | `(TestUnionOptions or long)` |
//! | an object is the record | `(record<DOMString, long> or DOMString)` |
//! | an object is itself | `(object or DOMString)` |
//! | a view is the view, a buffer the buffer, the rest the string (issue 19) | `(ArrayBufferView or ArrayBuffer or DOMString)` |
//! | a boolean is the boolean, a number is the number, the rest is the string | `(boolean or DOMString or double)` |
//! | with no string, the rest converts to the number | `(long or boolean)` |
//! | with no string and no number, the rest converts to the boolean | `(sequence<long> or boolean)` |
//! | `null` and `undefined` are the null of a nullable union | `(boolean or double)?` |
//! | an object that is an interface of the union is that interface | `(Node or DOMString)`, `(DOMString or Node)` |
//!
//! A union with an interface among its members is generic over `DomTypes`, which the test build has no
//! implementation of on Boa yet (issue 21). So `(Node or DOMString)` and `(DOMString or Node)` are written here
//! by hand, in the text that the generator writes for them (the golden `GenericUnionTypes.rs`), with `D::Node`
//! written `Node`, and so is the interface that takes and gives them (the golden `TestUnionsBinding.rs`):
//!
//! ```webidl
//! typedef (DOMString or long) TestStringOrNumber;
//! interface TestUnions {
//!   attribute TestStringOrNumber value;
//!   undefined set((DOMString or Node) target, optional (boolean or double)? flag = null);
//!   (Node or DOMString)? find(DOMString name);
//! };
//! ```
//!
//! The rule that is not here waits for the members that it names: a callback function (issue 17, which is done:
//! `callbacks.rs` has the callbacks, and the golden `GenericUnionTypes.rs` has `TestCallbackOrString`).
//!
//! Every test runs on a thread of its own that ends in order and fails if a DOM object is still alive, with or
//! without `gc-stress`.

#![allow(
    non_snake_case,
    unused_variables,
    clippy::let_unit_value,
    clippy::needless_return
)]

use dom_struct::dom_struct;
use js::context::JSContext;
use js::conversions::{ConversionResult, FromJSValConvertible, ToJSValConvertible};
use js::dom::interface::{
    Attributes, Context, Function, JsResult, JsValue, Member, NativeFn, prototype_object,
};
use js::dom::{set_world_prototype, wrap_object};
use js::error::throw_type_error;
use js::interop::object_to_pointer;
use js::jsval::UndefinedValue;
use js::rooted;
use js::rust::{HandleValue, MutableHandleValue};
use js::typedarray::ArrayBufferU8;
use script_bindings::buffer_source::HeapBufferSource;
use script_bindings::cell::DomRefCell;
use script_bindings::codegen::GenericBindings::TestUnionRulesBinding::TestUnionOptions;
use script_bindings::codegen::GenericUnionTypes::{
    self, ArrayBufferViewOrArrayBufferOrString, BooleanOrDouble, BooleanOrStringOrDouble,
    LongOrBoolean, LongSequenceOrBoolean, LongSequenceOrString, ObjectOrString,
    StringLongRecordOrString, StringOrLong, StringSequenceOrStringStringRecord,
    StringStringOrLongRecordOrBoolean, TestUnionOptionsOrLong,
};
use script_bindings::conversions::{StringificationBehavior, root_from_handlevalue};
use script_bindings::dom::MutNullableDom;
use script_bindings::domstring::DOMString;
use script_bindings::js::{
    JS_ClearPendingException, JS_GetPendingException, JS_IsExceptionPending,
};
use script_bindings::num::Finite;
use script_bindings::record::Record;
use script_bindings::root::{DomRoot, MaybeUnreflectedDom};
use script_bindings::utils::{generic_getter, generic_method, generic_setter};

use crate::dom::types::{Document, Element, EventTarget, Node};
use crate::harness::Page;
use crate::{ID, Reflector, with_page};

// --- Converting a value that script made -------------------------------------------------------

/// What a conversion gave.
enum Outcome<T> {
    Value(T),
    /// No member took the value, and no exception is pending: the caller throws the `TypeError`.
    Failure(String),
    /// The exception that the conversion threw, as a string (`RangeError: the message`).
    Threw(String),
}

/// Converts what `code` evaluates to.
#[track_caller]
fn convert<T: FromJSValConvertible<Config = ()>>(page: &mut Page<'_>, code: &str) -> Outcome<T> {
    page.with_value(code, |cx, value| match T::from_jsval(cx, value, ()) {
        Ok(ConversionResult::Success(value)) => {
            assert!(!JS_IsExceptionPending(cx));
            Outcome::Value(value)
        },
        Ok(ConversionResult::Failure(message)) => {
            assert!(!JS_IsExceptionPending(cx));
            Outcome::Failure(message.to_string_lossy().into_owned())
        },
        Err(()) => Outcome::Threw(take_exception(cx)),
    })
}

/// The pending exception as a string, which is taken off the context.
fn take_exception(cx: &mut JSContext) -> String {
    rooted!(&in(cx) let mut exception = UndefinedValue());
    assert!(
        JS_GetPendingException(cx, exception.handle_mut()),
        "a conversion that fails with `Err` leaves an exception pending"
    );
    JS_ClearPendingException(cx);
    match String::from_jsval(cx, exception.handle(), ()) {
        Ok(ConversionResult::Success(text)) => text,
        _ => panic!("an exception has a string"),
    }
}

/// The value that `code` converts to.
///
/// # Panics
/// If the conversion fails or throws.
#[track_caller]
fn value_of<T: FromJSValConvertible<Config = ()>>(page: &mut Page<'_>, code: &str) -> T {
    match convert(page, code) {
        Outcome::Value(value) => value,
        Outcome::Failure(message) => panic!("`{code}` did not convert: {message}"),
        Outcome::Threw(exception) => panic!("`{code}` threw {exception}"),
    }
}

/// Checks that each value converts to the member that the pattern names, and that the member holds what the
/// expression after `=>` says.
macro_rules! converts {
    ($page:expr, $($code:expr, $pattern:pat => $check:expr;)+) => {
        $(
            match value_of($page, $code) {
                $pattern => assert!($check, "`{}` converted to the member, with another value", $code),
                #[allow(unreachable_patterns)]
                _ => panic!("`{}` converted to another member", $code),
            }
        )+
    };
}

/// Checks that converting each value throws an exception whose string starts with `kind`.
#[track_caller]
fn throws<T: FromJSValConvertible<Config = ()>>(page: &mut Page<'_>, kind: &str, codes: &[&str]) {
    for code in codes {
        match convert::<T>(page, code) {
            Outcome::Threw(exception) => {
                assert!(exception.starts_with(kind), "`{code}` threw {exception}")
            },
            Outcome::Failure(message) => panic!("`{code}` did not convert: {message}"),
            Outcome::Value(_) => panic!("`{code}` converted"),
        }
    }
}

/// The keys and the values of a record, as `key=value,key=value`.
fn entries<V>(record: &Record<DOMString, V>, show: impl Fn(&V) -> String) -> String {
    record
        .iter()
        .map(|(key, value)| format!("{key}={}", show(value)))
        .collect::<Vec<_>>()
        .join(",")
}

// --- The rules, with the generated unions ------------------------------------------------------

#[test]
fn an_object_that_is_iterable_is_the_sequence_and_any_other_value_is_the_string() {
    with_page(|page| {
        converts! { page,
            "[1, 2]", LongSequenceOrString::LongSequence(numbers) => numbers == [1, 2];
            "new Set([3])", LongSequenceOrString::LongSequence(numbers) => numbers == [3];
            "[]", LongSequenceOrString::LongSequence(numbers) => numbers.is_empty();
            // A string is iterable, and is not an object.
            "'abc'", LongSequenceOrString::String(text) => text == "abc";
            "5", LongSequenceOrString::String(text) => text == "5";
            "true", LongSequenceOrString::String(text) => text == "true";
            "null", LongSequenceOrString::String(text) => text == "null";
            "undefined", LongSequenceOrString::String(text) => text == "undefined";
            // An object with no `Symbol.iterator` method is not the sequence.
            "({})", LongSequenceOrString::String(text) => text == "[object Object]";
            "({ [Symbol.iterator]: null, toString() { return 'named'; } })",
                LongSequenceOrString::String(text) => text == "named";
        }
        // Once the value is the sequence, what does not convert is an error, and not the string.
        throws::<LongSequenceOrString>(
            page,
            "RangeError",
            &[
                "[1, { valueOf() { throw new RangeError('no number'); } }]",
                "({ get [Symbol.iterator]() { throw new RangeError('no method'); } })",
                "({ toString() { throw new RangeError('no string'); } })",
            ],
        );
        throws::<LongSequenceOrString>(page, "TypeError", &["({ [Symbol.iterator]: 5 })"]);
    });
}

#[test]
fn an_object_is_the_sequence_if_it_is_iterable_and_the_record_if_it_is_not() {
    with_page(|page| {
        converts! { page,
            "['a', 'b']", StringSequenceOrStringStringRecord::StringSequence(items) => items == ["a", "b"];
            // A map is iterable: its items are its entries, each an array, which is a string here.
            "new Map([['k', 'v']])",
                StringSequenceOrStringStringRecord::StringSequence(items) => items == ["k,v"];
            "({ a: 'x', b: 'y' })",
                StringSequenceOrStringStringRecord::StringStringRecord(record) =>
                    entries(&record, DOMString::to_string) == "a=x,b=y";
            "({})", StringSequenceOrStringStringRecord::StringStringRecord(record) => record.is_empty();
        }
        // Neither member takes a value that is not an object: the caller throws the `TypeError`.
        for code in ["5", "'text'", "true", "null", "undefined"] {
            match convert::<StringSequenceOrStringStringRecord>(page, code) {
                Outcome::Failure(message) => assert_eq!(
                    message,
                    "argument could not be converted to any of: StringSequence, StringStringRecord"
                ),
                _ => panic!("`{code}` converted or threw"),
            }
        }
    });
}

#[test]
fn an_object_null_and_undefined_are_the_dictionary() {
    with_page(|page| {
        converts! { page,
            "({ count: 3, name: 'n' })", TestUnionOptionsOrLong::TestUnionOptions(options) =>
                options.count == 3 && options.name.is_some_and(|name| name == "n");
            // `null` and `undefined` are the dictionary with nothing given, and so is any object.
            "null", TestUnionOptionsOrLong::TestUnionOptions(options) =>
                options.count == 0 && options.name.is_none();
            "undefined", TestUnionOptionsOrLong::TestUnionOptions(options) =>
                options.count == 0 && options.name.is_none();
            "[]", TestUnionOptionsOrLong::TestUnionOptions(options) => options.count == 0;
            "(() => 1)", TestUnionOptionsOrLong::TestUnionOptions(options) => options.count == 0;
            "7", TestUnionOptionsOrLong::Long(number) => number == 7;
            "'8'", TestUnionOptionsOrLong::Long(number) => number == 8;
            "true", TestUnionOptionsOrLong::Long(number) => number == 1;
            "'text'", TestUnionOptionsOrLong::Long(number) => number == 0;
        }
        // A member of the dictionary that does not convert is an error, and not the number.
        throws::<TestUnionOptionsOrLong>(
            page,
            "RangeError",
            &["({ count: { valueOf() { throw new RangeError('no count'); } } })"],
        );
    });
}

#[test]
fn an_object_is_the_record() {
    with_page(|page| {
        converts! { page,
            "({ a: 1, b: '2' })", StringLongRecordOrString::StringLongRecord(record) =>
                entries(&record, i32::to_string) == "a=1,b=2";
            "[5, 6]", StringLongRecordOrString::StringLongRecord(record) =>
                entries(&record, i32::to_string) == "0=5,1=6";
            "'text'", StringLongRecordOrString::String(text) => text == "text";
            "9", StringLongRecordOrString::String(text) => text == "9";
            "null", StringLongRecordOrString::String(text) => text == "null";
        }
        throws::<StringLongRecordOrString>(
            page,
            "RangeError",
            &["({ get a() { throw new RangeError('no value'); } })"],
        );
    });
}

#[test]
fn an_object_is_itself_and_the_union_keeps_it_alive() {
    with_page(|page| {
        // The same object, in a `RootedTraceableBox` of a `Heap`: a root wherever the union goes.
        let same = page.with_value("globalThis.thing = { tag: 'kept' }; thing", |cx, value| {
            match ObjectOrString::from_jsval(cx, value, ()) {
                Ok(ConversionResult::Success(ObjectOrString::Object(object))) => {
                    object.get() == value.to_object()
                },
                _ => false,
            }
        });
        assert!(same);

        let union: ObjectOrString = value_of(page, "thing");
        // Script lets go of the object: the union alone holds it, across collections.
        page.check(
            "delete globalThis.thing;
            for (let i = 0; i < 1000; i++) { ({ garbage: [i] }); }
            return true;",
        );
        page.define_value("back", |cx, rval| union.to_jsval(cx, rval));
        page.check("return back.tag === 'kept';");
        drop(union);

        converts! { page,
            "(() => 1)", ObjectOrString::Object(object) => !object.get().is_null();
            "[]", ObjectOrString::Object(object) => !object.get().is_null();
            "'text'", ObjectOrString::String(text) => text == "text";
            "5", ObjectOrString::String(text) => text == "5";
            "null", ObjectOrString::String(text) => text == "null";
        }
    });
}

#[test]
fn a_view_is_the_view_a_buffer_is_the_buffer_and_every_other_value_is_the_string() {
    with_page(|page| {
        converts! { page,
            "new Uint8Array([1, 2])", ArrayBufferViewOrArrayBufferOrString::ArrayBufferView(view) => view.len() == 2;
            // The length of a view of any kind is in bytes.
            "new Float64Array(3)", ArrayBufferViewOrArrayBufferOrString::ArrayBufferView(view) => view.len() == 24;
            "new DataView(new ArrayBuffer(4), 1, 2)",
                ArrayBufferViewOrArrayBufferOrString::ArrayBufferView(view) => view.len() == 2;
            "new ArrayBuffer(5)", ArrayBufferViewOrArrayBufferOrString::ArrayBuffer(buffer) => buffer.len() == 5;
            "'text'", ArrayBufferViewOrArrayBufferOrString::String(text) => text == "text";
            "5", ArrayBufferViewOrArrayBufferOrString::String(text) => text == "5";
            "null", ArrayBufferViewOrArrayBufferOrString::String(text) => text == "null";
            "({})", ArrayBufferViewOrArrayBufferOrString::String(text) => text == "[object Object]";
            "[1, 2]", ArrayBufferViewOrArrayBufferOrString::String(text) => text == "1,2";
            // A `SharedArrayBuffer` is not an `ArrayBuffer`, and none of the buffer sources here is `[AllowShared]`.
            "new SharedArrayBuffer(2)", ArrayBufferViewOrArrayBufferOrString::String(text) => text == "[object SharedArrayBuffer]";
            "new Uint8Array(new SharedArrayBuffer(2))",
                ArrayBufferViewOrArrayBufferOrString::String(text) => text == "0,0";
        }
        // A buffer that was detached is a buffer, with no bytes (Rust detaches it here, as the DOM does).
        page.with_value("globalThis.gone = new ArrayBuffer(5); gone", |cx, value| {
            rooted!(&in(cx) let buffer = value.to_object());
            assert!(HeapBufferSource::<ArrayBufferU8>::new(buffer.handle()).detach_buffer(cx));
        });
        converts! { page,
            "gone", ArrayBufferViewOrArrayBufferOrString::ArrayBuffer(buffer) => buffer.is_empty();
        }
        // A union that holds a buffer keeps it alive, and writes it as the same object.
        let union: ArrayBufferViewOrArrayBufferOrString =
            value_of(page, "globalThis.thing = new Uint8Array([7, 8]); thing");
        page.check(
            "delete globalThis.thing;
            for (let i = 0; i < 1000; i++) { ({ garbage: [i] }); }
            return true;",
        );
        page.define_value("back", |cx, rval| union.to_jsval(cx, rval));
        page.check("return back instanceof Uint8Array && back.join() === '7,8';");
        drop(union);
    });
}

#[test]
fn a_boolean_is_the_boolean_a_number_is_the_number_and_every_other_value_is_the_string() {
    with_page(|page| {
        converts! { page,
            "true", BooleanOrStringOrDouble::Boolean(flag) => flag;
            "false", BooleanOrStringOrDouble::Boolean(flag) => !flag;
            "1.5", BooleanOrStringOrDouble::Double(number) => *number == 1.5;
            "7", BooleanOrStringOrDouble::Double(number) => *number == 7.0;
            "'text'", BooleanOrStringOrDouble::String(text) => text == "text";
            "''", BooleanOrStringOrDouble::String(text) => text.is_empty();
            "null", BooleanOrStringOrDouble::String(text) => text == "null";
            "undefined", BooleanOrStringOrDouble::String(text) => text == "undefined";
            "({})", BooleanOrStringOrDouble::String(text) => text == "[object Object]";
            "[1, 2]", BooleanOrStringOrDouble::String(text) => text == "1,2";
            // An object that wraps a boolean or a number is an object: the string.
            "new Boolean(true)", BooleanOrStringOrDouble::String(text) => text == "true";
            "new Number(3)", BooleanOrStringOrDouble::String(text) => text == "3";
        }
        // A number is the `double`, which is restricted: it is not the string when it is not finite.
        throws::<BooleanOrStringOrDouble>(page, "TypeError", &["NaN", "Infinity", "-Infinity"]);
    });
}

#[test]
fn with_no_string_a_value_that_is_neither_a_boolean_nor_a_number_converts_to_the_number() {
    with_page(|page| {
        converts! { page,
            "false", LongOrBoolean::Boolean(flag) => !flag;
            "true", LongOrBoolean::Boolean(flag) => flag;
            "3", LongOrBoolean::Long(number) => number == 3;
            "2.9", LongOrBoolean::Long(number) => number == 2;
            "'12'", LongOrBoolean::Long(number) => number == 12;
            "'text'", LongOrBoolean::Long(number) => number == 0;
            "null", LongOrBoolean::Long(number) => number == 0;
            "undefined", LongOrBoolean::Long(number) => number == 0;
            "({})", LongOrBoolean::Long(number) => number == 0;
            "[7]", LongOrBoolean::Long(number) => number == 7;
            "({ valueOf() { return 41; } })", LongOrBoolean::Long(number) => number == 41;
        }
        throws::<LongOrBoolean>(
            page,
            "RangeError",
            &["({ valueOf() { throw new RangeError('no number'); } })"],
        );
    });
}

#[test]
fn with_no_string_and_no_number_every_other_value_converts_to_the_boolean() {
    with_page(|page| {
        converts! { page,
            "[1]", LongSequenceOrBoolean::LongSequence(numbers) => numbers == [1];
            "true", LongSequenceOrBoolean::Boolean(flag) => flag;
            "0", LongSequenceOrBoolean::Boolean(flag) => !flag;
            "1", LongSequenceOrBoolean::Boolean(flag) => flag;
            "''", LongSequenceOrBoolean::Boolean(flag) => !flag;
            "'text'", LongSequenceOrBoolean::Boolean(flag) => flag;
            "null", LongSequenceOrBoolean::Boolean(flag) => !flag;
            "undefined", LongSequenceOrBoolean::Boolean(flag) => !flag;
            // An object that is not iterable is not the sequence, and every object is true.
            "({})", LongSequenceOrBoolean::Boolean(flag) => flag;
        }
    });
}

#[test]
fn null_and_undefined_are_the_null_of_a_nullable_union() {
    with_page(|page| {
        converts! { page,
            "null", Option::<BooleanOrDouble>::None => true;
            "undefined", Option::<BooleanOrDouble>::None => true;
            "false", Some(BooleanOrDouble::Boolean(flag)) => !flag;
            "0", Some(BooleanOrDouble::Double(number)) => *number == 0.0;
            "'2.5'", Some(BooleanOrDouble::Double(number)) => *number == 2.5;
            "null", Option::<LongSequenceOrString>::None => true;
            "'null'", Some(LongSequenceOrString::String(text)) => text == "null";
        }
    });
}

#[test]
fn a_union_in_a_sequence_and_in_a_record_is_converted_for_each_item() {
    with_page(|page| {
        let show = |item: &StringOrLong| match item {
            StringOrLong::String(text) => format!("string {text}"),
            StringOrLong::Long(number) => format!("long {number}"),
        };
        let items: Vec<StringOrLong> = value_of(page, "[1, 'a', 2.7, null]");
        assert_eq!(
            items.iter().map(show).collect::<Vec<_>>(),
            ["long 1", "string a", "long 2", "string null"]
        );
        converts! { page,
            "({ a: 'x', b: 2 })",
                StringStringOrLongRecordOrBoolean::StringStringOrLongRecord(record) =>
                    entries(&record, show) == "a=string x,b=long 2";
            "true", StringStringOrLongRecordOrBoolean::Boolean(flag) => flag;
            "0", StringStringOrLongRecordOrBoolean::Boolean(flag) => !flag;
        }
    });
}

#[test]
fn each_member_is_written_as_the_value_of_its_own_type() {
    with_page(|page| {
        let mut record = Record::new();
        record.insert(DOMString::from("a"), 1);
        let values: [(&str, Box<dyn ToJSValConvertible>); 9] = [
            (
                "sequence",
                Box::new(LongSequenceOrString::LongSequence(vec![1, 2])),
            ),
            (
                "string",
                Box::new(LongSequenceOrString::String(DOMString::from("text"))),
            ),
            (
                "record",
                Box::new(StringLongRecordOrString::StringLongRecord(record)),
            ),
            (
                "dictionary",
                Box::new(TestUnionOptionsOrLong::TestUnionOptions(TestUnionOptions {
                    count: 4,
                    name: Some(DOMString::from("n")),
                })),
            ),
            ("number", Box::new(TestUnionOptionsOrLong::Long(9))),
            ("flag", Box::new(LongOrBoolean::Boolean(true))),
            (
                "double",
                Box::new(BooleanOrStringOrDouble::Double(Finite::wrap(1.5))),
            ),
            ("nothing", Box::new(Option::<BooleanOrDouble>::None)),
            (
                "items",
                Box::new(vec![
                    StringOrLong::Long(1),
                    StringOrLong::String(DOMString::from("a")),
                ]),
            ),
        ];
        for (name, value) in &values {
            page.define_value(name, |cx, rval| (**value).to_jsval(cx, rval));
        }
        page.check(
            "return Array.isArray(sequence) && sequence.join() === '1,2' && string === 'text' &&
                Object.getPrototypeOf(record) === Object.prototype && Object.keys(record).join() === 'a' &&
                record.a === 1 && dictionary.count === 4 && dictionary.name === 'n' && number === 9 &&
                flag === true && double === 1.5 && nothing === null &&
                Array.isArray(items) && items.length === 2 && items[0] === 1 && items[1] === 'a';",
        );
    });
}

// --- An interface among the members: the unions, in the text that the generator writes ---------

#[derive(JSTraceable)]
enum NodeOrString {
    Node(DomRoot<Node>),
    String(DOMString),
}

impl ToJSValConvertible for NodeOrString {
    fn to_jsval(&self, cx: &mut JSContext, rval: MutableHandleValue) {
        match *self {
            NodeOrString::Node(ref inner) => inner.to_jsval(cx, rval),
            NodeOrString::String(ref inner) => inner.to_jsval(cx, rval),
        }
    }
}

impl FromJSValConvertible for NodeOrString {
    type Config = ();
    fn from_jsval(
        cx: &mut JSContext,
        value: HandleValue,
        _option: (),
    ) -> Result<ConversionResult<NodeOrString>, ()> {
        if value.get().is_object() {
            match unsafe { NodeOrString::TryConvertToNode(cx, value) } {
                Err(_) => return Err(()),
                Ok(Some(value)) => return Ok(ConversionResult::Success(NodeOrString::Node(value))),
                Ok(None) => (),
            }
        }

        match unsafe { NodeOrString::TryConvertToString(cx, value) } {
            Err(_) => return Err(()),
            Ok(Some(value)) => return Ok(ConversionResult::Success(NodeOrString::String(value))),
            Ok(None) => (),
        }

        Ok(ConversionResult::Failure(
            c"argument could not be converted to any of: Node".into(),
        ))
    }
}

impl NodeOrString {
    unsafe fn TryConvertToNode(
        cx: &mut JSContext,
        value: HandleValue,
    ) -> Result<Option<DomRoot<Node>>, ()> {
        Ok(Some(match root_from_handlevalue(cx, value) {
            Ok(val) => val,
            Err(()) => {
                return Ok(None);
            },
        }))
    }

    unsafe fn TryConvertToString(
        cx: &mut JSContext,
        value: HandleValue,
    ) -> Result<Option<DOMString>, ()> {
        Ok(Some(
            match FromJSValConvertible::from_jsval(cx, value, StringificationBehavior::Default) {
                Ok(ConversionResult::Success(value)) => value,
                Ok(ConversionResult::Failure(error)) => {
                    return Ok(None);
                },
                _ => {
                    return Err(());
                },
            },
        ))
    }
}

#[derive(JSTraceable)]
enum StringOrNode {
    String(DOMString),
    Node(DomRoot<Node>),
}

impl ToJSValConvertible for StringOrNode {
    fn to_jsval(&self, cx: &mut JSContext, rval: MutableHandleValue) {
        match *self {
            StringOrNode::String(ref inner) => inner.to_jsval(cx, rval),
            StringOrNode::Node(ref inner) => inner.to_jsval(cx, rval),
        }
    }
}

impl FromJSValConvertible for StringOrNode {
    type Config = ();
    fn from_jsval(
        cx: &mut JSContext,
        value: HandleValue,
        _option: (),
    ) -> Result<ConversionResult<StringOrNode>, ()> {
        if value.get().is_object() {
            match unsafe { StringOrNode::TryConvertToNode(cx, value) } {
                Err(_) => return Err(()),
                Ok(Some(value)) => return Ok(ConversionResult::Success(StringOrNode::Node(value))),
                Ok(None) => (),
            }
        }

        match unsafe { StringOrNode::TryConvertToString(cx, value) } {
            Err(_) => return Err(()),
            Ok(Some(value)) => return Ok(ConversionResult::Success(StringOrNode::String(value))),
            Ok(None) => (),
        }

        Ok(ConversionResult::Failure(
            c"argument could not be converted to any of: Node".into(),
        ))
    }
}

impl StringOrNode {
    unsafe fn TryConvertToString(
        cx: &mut JSContext,
        value: HandleValue,
    ) -> Result<Option<DOMString>, ()> {
        Ok(Some(
            match FromJSValConvertible::from_jsval(cx, value, StringificationBehavior::Default) {
                Ok(ConversionResult::Success(value)) => value,
                Ok(ConversionResult::Failure(error)) => {
                    return Ok(None);
                },
                _ => {
                    return Err(());
                },
            },
        ))
    }

    unsafe fn TryConvertToNode(
        cx: &mut JSContext,
        value: HandleValue,
    ) -> Result<Option<DomRoot<Node>>, ()> {
        Ok(Some(match root_from_handlevalue(cx, value) {
            Ok(val) => val,
            Err(()) => {
                return Ok(None);
            },
        }))
    }
}

// --- The interface -------------------------------------------------------------------------------

/// The DOM struct: the last `value`, the node that `set` was given last, and what `set` was given, in words.
#[dom_struct]
struct TestUnions {
    reflector_: Reflector,
    #[ignore_malloc_size_of = "a test struct"]
    value: DomRefCell<StringOrLong>,
    node: MutNullableDom<Node>,
    seen: DomRefCell<String>,
}

script_bindings::bridge!(unsafe TestUnions);

/// What the `…Methods` trait is.
impl TestUnions {
    fn Value(&self) -> StringOrLong {
        match &*self.value.borrow() {
            StringOrLong::String(text) => StringOrLong::String(text.clone()),
            StringOrLong::Long(number) => StringOrLong::Long(*number),
        }
    }

    fn SetValue(&self, value: StringOrLong) {
        *self.value.borrow_mut() = value;
    }

    fn Set(&self, target: StringOrNode, flag: Option<BooleanOrDouble>) {
        let target = match target {
            StringOrNode::String(text) => format!("string {text}"),
            StringOrNode::Node(node) => {
                self.node.set(Some(&*node));
                "node".to_owned()
            },
        };
        let flag = match flag {
            None => "no flag".to_owned(),
            Some(BooleanOrDouble::Boolean(flag)) => format!("boolean {flag}"),
            Some(BooleanOrDouble::Double(number)) => format!("double {}", *number),
        };
        *self.seen.borrow_mut() = format!("{target}, {flag}");
    }

    /// `seen` gives what `set` was given last, `node` the node that it was given last (`null` if none), and
    /// `nothing` gives `null`; any other name comes back.
    fn Find(&self, name: DOMString) -> Option<NodeOrString> {
        if name == "seen" {
            Some(NodeOrString::String(DOMString::from(
                self.seen.borrow().clone(),
            )))
        } else if name == "node" {
            self.node.get().map(NodeOrString::Node)
        } else if name == "nothing" {
            None
        } else {
            Some(NodeOrString::String(name))
        }
    }
}

// --- The native functions: the text that the generator writes ---------------------------------

fn set(this: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    generic_method::<TestUnions>(this, args, context, 2, |cx, this, args, rval| {
        let argc = args.argc();
        if argc < 1 {
            throw_type_error(cx, c"Not enough arguments to \"TestUnions.set\".");
            return false;
        }
        let arg0: StringOrNode = match FromJSValConvertible::from_jsval(cx, args.get(0), ()) {
            Ok(ConversionResult::Success(value)) => value,
            Ok(ConversionResult::Failure(error)) => {
                throw_type_error(cx, error.as_ref());
                return false;
            },
            _ => {
                return false;
            },
        };
        let arg1: Option<GenericUnionTypes::BooleanOrDouble> = if args.get(1).is_undefined() {
            None
        } else {
            match FromJSValConvertible::from_jsval(cx, args.get(1), ()) {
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
        let result: () = this.Set(arg0, arg1);

        (result).to_jsval(cx, rval);
        return true;
    })
}

fn find(this: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    generic_method::<TestUnions>(this, args, context, 1, |cx, this, args, rval| {
        let argc = args.argc();
        if argc < 1 {
            throw_type_error(cx, c"Not enough arguments to \"TestUnions.find\".");
            return false;
        }
        let arg0: DOMString = match FromJSValConvertible::from_jsval(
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
        let result: Option<NodeOrString> = this.Find(arg0);

        (result).to_jsval(cx, rval);
        return true;
    })
}

fn get_value(this: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    generic_getter::<TestUnions>(this, args, context, |cx, this, rval| {
        let result: GenericUnionTypes::StringOrLong = this.Value();

        (result).to_jsval(cx, rval);
        return true;
    })
}

fn set_value(this: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    generic_setter::<TestUnions>(this, args, context, |cx, this, args| {
        let arg0: GenericUnionTypes::StringOrLong =
            match FromJSValConvertible::from_jsval(cx, args.get(0), ()) {
                Ok(ConversionResult::Success(value)) => value,
                Ok(ConversionResult::Failure(error)) => {
                    throw_type_error(cx, error.as_ref());
                    return false;
                },
                _ => {
                    return false;
                },
            };
        let result: () = this.SetValue(arg0);

        true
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
    operation("set", set),
    operation("find", find),
    Member {
        name: "value",
        length: 0,
        function: Function::Accessor {
            getter: get_value,
            setter: Some(set_value),
        },
        attributes: Attributes::ATTRIBUTE,
        condition: None,
    },
];

// --- The page ------------------------------------------------------------------------------------

/// The page with an object of the interface (`unions`), a `Node` (`node`), an `Element` and a `Document`, which
/// are nodes too (`element`, `document`), and an `EventTarget` that is not a node (`target`).
fn with_the_interface(test: impl FnOnce(&mut Page<'_>) + Send + 'static) {
    with_page(|page| {
        let global = page.global_object();
        let (roots, objects) = page.in_the_realm(|realm| {
            for (id, members) in [
                (ID::TestUnions, MEMBERS),
                (ID::EventTarget, &[][..]),
                (ID::Node, &[][..]),
                (ID::Element, &[][..]),
                (ID::Document, &[][..]),
            ] {
                let prototype = prototype_object(realm, &global, None, members);
                set_world_prototype(realm, id as u16, &prototype);
            }
            let unions = MaybeUnreflectedDom::from_box(Box::new(TestUnions {
                reflector_: Reflector::new(),
                value: DomRefCell::new(StringOrLong::Long(0)),
                node: MutNullableDom::new(None),
                seen: DomRefCell::new(String::new()),
            }))
            .into_root();
            let target =
                MaybeUnreflectedDom::from_box(Box::new(EventTarget::for_a_test())).into_root();
            let node = MaybeUnreflectedDom::from_box(Box::new(Node::for_a_test())).into_root();
            let element =
                MaybeUnreflectedDom::from_box(Box::new(Element::for_a_test())).into_root();
            let document =
                MaybeUnreflectedDom::from_box(Box::new(Document::for_a_test())).into_root();
            let objects = [
                ("unions", wrap_object(&*unions, realm)),
                ("target", wrap_object(&*target, realm)),
                ("node", wrap_object(&*node, realm)),
                ("element", wrap_object(&*element, realm)),
                ("document", wrap_object(&*document, realm)),
            ]
            .map(|(name, object)| (name, object_to_pointer(realm, &object)));
            ((unions, target, node, element, document), objects)
        });
        for (name, object) in objects {
            page.define_object(name, object);
        }
        drop(roots);
        test(page);
    });
}

// --- From script ---------------------------------------------------------------------------------

#[test]
fn an_object_that_is_an_interface_of_the_union_is_that_interface() {
    with_the_interface(|page| {
        // A node, and what derives from `Node`, by the prototype id of the wrapper: the same object comes back.
        for name in ["node", "element", "document"] {
            page.check(&format!(
                "unions.set({name});
                return unions.find('seen') === 'node, no flag' && unions.find('node') === {name};"
            ));
        }
        // A DOM object of another interface is not the node, and neither is a plain object, an array or a
        // function, or an object that has a node as its prototype: each is the string.
        page.check(
            "unions.set(target);
            return unions.find('seen') === 'string ' + String(target) + ', no flag' &&
                unions.find('node') === document;",
        );
        for (value, text) in [
            ("{ toString() { return 'named'; } }", "named"),
            ("[1, 2]", "1,2"),
            (
                "Object.create(node, { toString: { value: () => 'derived by script' } })",
                "derived by script",
            ),
        ] {
            page.check(&format!(
                "unions.set({value}); return unions.find('seen') === 'string {text}, no flag';"
            ));
        }
        // A value that is not an object is the string.
        for (value, text) in [
            ("'text'", "text"),
            ("5", "5"),
            ("null", "null"),
            ("true", "true"),
        ] {
            page.check(&format!(
                "unions.set({value}); return unions.find('seen') === 'string {text}, no flag';"
            ));
        }
        // The conversion of the string can throw, and the exception is what script sees.
        assert!(page.throws(
            "RangeError",
            "unions.set({ toString() { throw new RangeError('no string'); } });"
        ));
    });
}

#[test]
fn a_union_is_an_argument_an_optional_nullable_argument_a_result_and_an_attribute() {
    with_the_interface(|page| {
        // The optional, nullable union: missing, `undefined` and `null` are no flag.
        for (flag, seen) in [
            ("", "no flag"),
            (", undefined", "no flag"),
            (", null", "no flag"),
            (", true", "boolean true"),
            (", false", "boolean false"),
            (", 2.5", "double 2.5"),
            (", '3'", "double 3"),
        ] {
            page.check(&format!(
                "unions.set('x'{flag}); return unions.find('seen') === 'string x, {seen}';"
            ));
        }
        // No member of `(boolean or double)` takes an object as it is: it converts to the number, and one that
        // is not a number is not a `double`.
        assert!(page.throws("TypeError", "unions.set('x', {});"));
        assert!(page.throws("TypeError", "unions.set('x', NaN);"));
        // The nullable result: a node, a string, and `null`.
        page.check(
            "unions.set(element);
            return unions.find('node') === element && unions.find('other') === 'other' &&
                unions.find('nothing') === null;",
        );
        // The attribute: a number is the `long`, and every other value is the string.
        page.check(
            "const read = [];
            for (const value of [7, 2.9, 'text', true, null, { toString() { return 'named'; } }]) {
                unions.value = value;
                read.push(typeof unions.value + ' ' + unions.value);
            }
            return read.join() === 'number 7,number 2,string text,string true,string null,string named';",
        );
        // Too few arguments.
        page.check(
            "try { unions.set(); } catch (e) {
                return e instanceof TypeError && e.message === 'Not enough arguments to \"TestUnions.set\".';
            }
            return false;",
        );
    });
}

#[test]
fn a_node_that_a_union_gave_is_kept_by_the_dom_object_and_freed_with_it() {
    with_the_interface(|page| {
        // The node is held by the DOM object alone, through the collector: script drops its own name for it.
        page.check(
            "element.tag = 'kept';
            unions.set(element);
            delete globalThis.element;
            for (let i = 0; i < 1000; i++) { ({ garbage: [i] }); }
            return unions.find('node').tag === 'kept';",
        );
    });
}
