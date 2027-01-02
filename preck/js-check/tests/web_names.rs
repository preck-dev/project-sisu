// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The names of `mozjs` that JSON, the console, form controls and WebDriver need (issue 10 of
//! `docs/design/boa-swap/milestone-4.md`), on both engines:
//!
//! | name | `mozjs` path |
//! | --- | --- |
//! | `JSONWriteCallback`, `ESClass`, `JSType`, `RegExpFlags`, `RegExpFlag_UnicodeSets`, `JSFunction`, `JS_GetFunctionArity`, `JS_DeprecatedStringHasLatin1Chars` | `mozjs::jsapi` |
//! | `ToNumber` | `mozjs::rust` |
//! | `HandleObject::null()`, `RootedGuard::take` | `mozjs::gc` |
//! | `ToJSON`, `JS_Stringify`, `JS_GetTwoByteStringCharsAndLength`, `JS_ValueToSource`, `GetBuiltinClass`, `JS_TypeOfValue`, `IsArgumentsObject`, `JS_GetElement`, `JS_CallFunctionName`, `MapEntries`, `MapSize`, `JS_ValueToFunction`, `JS_GetFunctionId`, `JS_GetFunctionDisplayId`, `NewUCRegExpObject`, `CheckRegExpSyntax`, `ObjectIsRegExp`, `ExecuteRegExpNoStatics` | `mozjs::rust::wrappers2` |
//!
//! Two of the functions are the tests that the issue asks for by name: `patterns` is the regular expression of
//! the `pattern` attribute, compiled with the `v` flag and matched as `htmlinputelement.rs` does it, and
//! `dates` is the date of `valueAsDate`, made and read as that file does it.
//!
//! Where the stand-in on Boa does not give what SpiderMonkey gives (the list is at the top of
//! `preck/js/src/boa/script/web.rs`), each engine's answer is asserted for that engine.

use std::ffi::{CString, c_void};
use std::ops::ControlFlow;
use std::ptr::{self, NonNull};
use std::slice;

use js::context::JSContext;
use js::conversions::jsstr_to_string;
use js::gc::Rootable;
use js::jsapi::{
    ClippedTime, ESClass, HandleValueArray, Heap, JS_DeprecatedStringHasLatin1Chars,
    JS_GetFunctionArity, JSObject, JSString, JSType, RegExpFlag_UnicodeSets, RegExpFlags,
};
use js::jsval::{Int32Value, JSVal, UndefinedValue};
use js::realm::CurrentRealm;
use js::rooted;
use js::rust::wrappers2::{
    CheckRegExpSyntax, DateGetMsecSinceEpoch, ExecuteRegExpNoStatics, GetBuiltinClass,
    IsArgumentsObject, JS_CallFunctionName, JS_ClearPendingException, JS_GetElement,
    JS_GetFunctionDisplayId, JS_GetFunctionId, JS_GetTwoByteStringCharsAndLength,
    JS_IsExceptionPending, JS_NewPlainObject, JS_Stringify, JS_TypeOfValue, JS_ValueToFunction,
    JS_ValueToSource, MapEntries, MapSize, NewDateObject, NewUCRegExpObject, ObjectIsDate,
    ObjectIsRegExp, ToJSON,
};
use js::rust::{
    CompileOptionsWrapper, HandleObject, HandleValue, MutableHandleObject, ToNumber, Trace,
    evaluate_script, for_of,
};

const BOA: bool = cfg!(feature = "boa");

/// Evaluates `code` in `global` and gives what it makes to `read`, in a rooted slot.
///
/// # Panics
/// If the script throws.
fn evaluate<R>(
    cx: &mut JSContext,
    global: HandleObject,
    code: &str,
    read: impl FnOnce(&mut JSContext, HandleValue) -> R,
) -> R {
    rooted!(&in(cx) let mut value = UndefinedValue());
    let options = CompileOptionsWrapper::new(cx, CString::new("web_names").unwrap(), 1);
    let finished = evaluate_script(cx, global, code, value.handle_mut(), options).is_ok();
    assert!(finished, "the script threw:\n{code}");
    read(cx, value.handle())
}

/// The text of a string of the engine.
fn text_of(cx: &mut JSContext, string: *mut JSString) -> String {
    let string = NonNull::new(string).expect("a string, not null");
    // SAFETY: the callers pass a string that a rooted slot or a rooted value holds.
    unsafe { jsstr_to_string(cx, string) }
}

/// Whether an exception is pending; it is cleared.
fn take_exception(cx: &mut JSContext) -> bool {
    // SAFETY: a live context.
    unsafe {
        let pending = JS_IsExceptionPending(cx);
        JS_ClearPendingException(cx);
        pending
    }
}

/// What the callback of `ToJSON` and `JS_Stringify` was given.
#[derive(Default)]
struct Written {
    calls: usize,
    units: Vec<u16>,
}

unsafe extern "C" fn write(buf: *const u16, len: u32, data: *mut c_void) -> bool {
    // SAFETY: `data` is the `Written` that the caller of `ToJSON` passed, and `buf` holds `len` code units.
    unsafe {
        let written = &mut *data.cast::<Written>();
        written.calls += 1;
        written
            .units
            .extend_from_slice(slice::from_raw_parts(buf, len as usize));
    }
    true
}

/// `ToJSON` of what `code` makes: the text, `Ok(None)` if the callback was not called, and `Err(())` if
/// stringifying threw (the exception is cleared).
fn to_json(cx: &mut JSContext, global: HandleObject, code: &str) -> Result<Option<String>, ()> {
    evaluate(cx, global, code, |cx, value| {
        let mut written = Written::default();
        // SAFETY: the handles are rooted or hold nothing, and the callback is given the `Written` it expects.
        let done = unsafe {
            ToJSON(
                cx,
                value,
                HandleObject::null(),
                HandleValue::null(),
                Some(write),
                (&raw mut written).cast(),
            )
        };
        if !done {
            assert!(take_exception(cx), "a failure leaves an exception");
            return Err(());
        }
        assert!(!take_exception(cx));
        Ok((written.calls > 0).then(|| String::from_utf16(&written.units).expect("well formed")))
    })
}

/// `JS_Stringify` of what `code` makes, with an indentation of two, as the console calls it for a DOM object.
fn stringify(cx: &mut JSContext, global: HandleObject, code: &str) -> Option<String> {
    evaluate(cx, global, code, |cx, value| {
        let mut written = Written::default();
        rooted!(&in(cx) let mut value = value.get());
        rooted!(&in(cx) let space = Int32Value(2));
        // SAFETY: as in `to_json`.
        let done = unsafe {
            JS_Stringify(
                cx,
                value.handle_mut(),
                HandleObject::null(),
                space.handle(),
                Some(write),
                (&raw mut written).cast(),
            )
        };
        if !done {
            assert!(take_exception(cx));
            return None;
        }
        Some(String::from_utf16(&written.units).expect("well formed"))
    })
}

/// JSON, as `serialize_jsval_to_json_utf8` (`ToJSON`) and the console (`JS_Stringify`) write it.
fn json(cx: &mut JSContext, global: HandleObject) {
    assert_eq!(
        to_json(
            cx,
            global,
            r#"({a: [1, 2, 3], b: "x", c: null, d: {e: true}})"#
        ),
        Ok(Some(
            r#"{"a":[1,2,3],"b":"x","c":null,"d":{"e":true}}"#.into()
        ))
    );
    assert_eq!(to_json(cx, global, "7.5"), Ok(Some("7.5".into())));
    assert_eq!(to_json(cx, global, "null"), Ok(Some("null".into())));
    // Text outside ASCII and outside the first plane is written as it is, and a quote is escaped.
    assert_eq!(
        to_json(cx, global, r#"'caf\u00e9 \u{1F600} "q"'"#),
        Ok(Some("\"caf\u{e9} \u{1F600} \\\"q\\\"\"".into()))
    );
    // A `toJSON` method is called, and a member that has no JSON is left out.
    assert_eq!(
        to_json(cx, global, "({toJSON() { return {n: 1}; }})"),
        Ok(Some(r#"{"n":1}"#.into()))
    );
    assert_eq!(
        to_json(cx, global, "({a: undefined, b() {}, c: 1})"),
        Ok(Some(r#"{"c":1}"#.into()))
    );
    // A value that has no JSON: the call succeeds and the callback is not called, which
    // `serialize_jsval_to_json_utf8` turns into a `TypeError`.
    assert_eq!(to_json(cx, global, "undefined"), Ok(None));
    assert_eq!(to_json(cx, global, "(function () {})"), Ok(None));
    // A cycle, and a `toJSON` that throws: false, with the exception pending.
    assert_eq!(to_json(cx, global, "var o = {}; o.o = o; o"), Err(()));
    assert_eq!(
        to_json(cx, global, "({toJSON() { throw new RangeError('no'); }})"),
        Err(())
    );

    assert_eq!(
        stringify(cx, global, "({a: 1, b: [true]})").as_deref(),
        Some("{\n  \"a\": 1,\n  \"b\": [\n    true\n  ]\n}")
    );
    // `JS_Stringify` writes `null` where `ToJSON` writes nothing.
    assert_eq!(stringify(cx, global, "undefined").as_deref(), Some("null"));
    assert_eq!(stringify(cx, global, "var p = {}; p.p = p; p"), None);
}

/// The code units of a string, as `js_string_to_code_units` reads them.
fn strings(cx: &mut JSContext, global: HandleObject) {
    // A string with a code unit above 255 is kept as UTF-16 by both engines; a lone surrogate stays one.
    evaluate(cx, global, r"'\u0100\ud800x'", |cx, value| {
        let string = value.get().to_string();
        // SAFETY: the string is held by the rooted value, and nothing allocates while its code units are read.
        unsafe {
            assert!(!JS_DeprecatedStringHasLatin1Chars(string));
            let mut length = 0;
            let units = JS_GetTwoByteStringCharsAndLength(cx, string, &mut length);
            assert!(!units.is_null());
            assert_eq!(slice::from_raw_parts(units, length), &[0x100, 0xD800, 0x78]);
        }
    });
    // A string of code units below 256: whichever way the engine keeps it, the way that it names reads it.
    evaluate(cx, global, r"'abc\u00e9'", |cx, value| {
        let string = value.get().to_string();
        // SAFETY: as above.
        let text = unsafe {
            if JS_DeprecatedStringHasLatin1Chars(string) {
                text_of(cx, string)
            } else {
                let mut length = 0;
                let units = JS_GetTwoByteStringCharsAndLength(cx, string, &mut length);
                String::from_utf16(slice::from_raw_parts(units, length)).expect("well formed")
            }
        };
        assert_eq!(text, "abc\u{e9}");
    });
}

/// `JS_ValueToSource` of what `code` makes.
fn source(cx: &mut JSContext, global: HandleObject, code: &str) -> String {
    evaluate(cx, global, code, |cx, value| {
        // SAFETY: the value is rooted, and the string is rooted at once.
        rooted!(&in(cx) let string = unsafe { JS_ValueToSource(cx, value) });
        assert!(!string.get().is_null(), "no source for:\n{code}");
        text_of(cx, string.get())
    })
}

/// The text that the console writes for a value.
fn sources(cx: &mut JSContext, global: HandleObject) {
    let mut wrong = Vec::new();
    for (code, text) in [
        ("undefined", "(void 0)"),
        ("null", "null"),
        ("true", "true"),
        ("1.5", "1.5"),
        ("-0", "-0"),
        ("0", "0"),
        ("NaN", "NaN"),
        ("-Infinity", "-Infinity"),
        (r#"'a"b\n\\'"#, r#""a\"b\n\\""#),
        (r"'caf\u00e9\u0100'", r#""caf\xE9\u0100""#),
        ("[1, 'a', [2], null]", r#"[1, "a", [2], null]"#),
        ("[]", "[]"),
        ("[1, , 3]", "[1, , 3]"),
        ("[1, ,]", "[1, ,]"),
        ("new Date(86400000)", "new Date(86400000)"),
        ("/a+b/gi", "/a+b/gi"),
        ("({})", "({})"),
        (
            "({a: 1, 'b c': 'x', 3: [true]})",
            r#"({3:[true], a:1, 'b c':"x"})"#,
        ),
        ("new Number(3)", "new Number(3)"),
        ("new Number(-0)", "new Number(-0)"),
        ("new String('s')", r#"new String("s")"#),
        ("new Boolean(false)", "new Boolean(false)"),
        (
            "({d: new Date(0), n: [new Number(1)]})",
            "({d:new Date(0), n:[new Number(1)]})",
        ),
        (
            "({'': 1, a_$1: 2, '1a': 3, 'a-b': 4})",
            "({'':1, a_$1:2, '1a':3, 'a-b':4})",
        ),
        ("[undefined, null, -0]", "[(void 0), null, -0]"),
        ("({s: 'it\\'s'})", r#"({s:"it's"})"#),
        ("({'it\\'s': 1})", r"({'it\'s':1})"),
        // An object inside itself is written empty.
        ("var c = {n: 1}; c.self = c; c", "({n:1, self:{}})"),
        ("var l = [1]; l.push(l); l", "[1, []]"),
    ] {
        let found = source(cx, global, code);
        if found != text {
            wrong.push((code, found));
        }
    }
    assert!(wrong.is_empty(), "other sources than expected: {wrong:#?}");

    // An error and a function: SpiderMonkey writes the file and the line of an error, and a function expression
    // in parentheses; the stand-in writes neither.
    let error = source(cx, global, "new TypeError('wrong')");
    let function = source(cx, global, "(function add(a, b) { return a + b; })");
    if BOA {
        assert_eq!(error, r#"(new TypeError("wrong"))"#);
        assert!(function.starts_with("function add(a, b)"), "{function}");
    } else {
        assert!(error.starts_with(r#"(new TypeError("wrong", "#), "{error}");
        assert_eq!(function, "(function add(a, b) { return a + b; })");
    }

    // A getter is not called, by either engine: SpiderMonkey writes it as a getter, and the stand-in leaves
    // an accessor out.
    let getter = source(
        cx,
        global,
        "({get broken() { throw new RangeError('no'); }, n: 1})",
    );
    if BOA {
        assert_eq!(getter, "({n:1})");
    } else {
        assert!(
            getter.contains("get broken()") && getter.contains("n:1"),
            "{getter}"
        );
    }

    // Reading the value throws (the keys of a proxy whose trap throws): null, with the exception pending.
    evaluate(
        cx,
        global,
        "new Proxy({}, {ownKeys() { throw new RangeError('no'); }})",
        |cx, value| {
            // SAFETY: the value is rooted.
            let string = unsafe { JS_ValueToSource(cx, value) };
            assert!(string.is_null());
            assert!(take_exception(cx));
        },
    );
}

/// `GetBuiltinClass` of the object that `code` makes.
fn class_of(cx: &mut JSContext, global: HandleObject, code: &str) -> ESClass {
    evaluate(cx, global, code, |cx, value| {
        assert!(value.get().is_object(), "not an object:\n{code}");
        rooted!(&in(cx) let object = value.get().to_object());
        let mut class = ESClass::Other;
        // SAFETY: the object is rooted.
        assert!(unsafe { GetBuiltinClass(cx, object.handle(), &mut class) });
        class
    })
}

/// The class of a built-in object, which the console chooses its text by, and `typeof`.
fn classes(cx: &mut JSContext, global: HandleObject) {
    let mut wrong = Vec::new();
    for (code, class) in [
        ("({})", ESClass::Object),
        ("Object.create(null)", ESClass::Object),
        ("[]", ESClass::Array),
        ("new Number(1)", ESClass::Number),
        ("new String('')", ESClass::String),
        ("new Boolean(true)", ESClass::Boolean),
        ("/a/", ESClass::RegExp),
        ("new ArrayBuffer(1)", ESClass::ArrayBuffer),
        ("new Date(0)", ESClass::Date),
        ("new Set()", ESClass::Set),
        ("new Map()", ESClass::Map),
        ("Promise.resolve(1)", ESClass::Promise),
        (
            "(function () { return arguments; })(1, 2)",
            ESClass::Arguments,
        ),
        (
            "(function () { 'use strict'; return arguments; })()",
            ESClass::Arguments,
        ),
        ("new Error('e')", ESClass::Error),
        ("new RangeError('e')", ESClass::Error),
        ("Object(1n)", ESClass::BigInt),
        ("(function () {})", ESClass::Function),
        ("(() => 1)", ESClass::Function),
        ("(class A {})", ESClass::Function),
        ("new Uint8Array(2)", ESClass::Other),
        ("new Proxy({}, {})", ESClass::Other),
        ("Object(Symbol('s'))", ESClass::Other),
    ] {
        let found = class_of(cx, global, code);
        if found != class {
            wrong.push((code, found));
        }
    }
    assert!(wrong.is_empty(), "other classes than expected: {wrong:#?}");
    // The stand-in cannot tell the iterator of a map from another object of the engine.
    let iterator = class_of(cx, global, "new Map().entries()");
    assert_eq!(
        iterator,
        if BOA {
            ESClass::Other
        } else {
            ESClass::MapIterator
        }
    );

    for (code, kind) in [
        ("undefined", JSType::JSTYPE_UNDEFINED),
        ("null", JSType::JSTYPE_OBJECT),
        ("({})", JSType::JSTYPE_OBJECT),
        ("[]", JSType::JSTYPE_OBJECT),
        ("(function () {})", JSType::JSTYPE_FUNCTION),
        ("(class A {})", JSType::JSTYPE_FUNCTION),
        ("'s'", JSType::JSTYPE_STRING),
        ("1", JSType::JSTYPE_NUMBER),
        ("0.5", JSType::JSTYPE_NUMBER),
        ("false", JSType::JSTYPE_BOOLEAN),
    ] {
        // SAFETY: the value is rooted.
        let found = evaluate(cx, global, code, |cx, value| unsafe {
            JS_TypeOfValue(cx, value)
        });
        assert_eq!(found, kind, "typeof {code}");
    }
}

/// Whether what `code` makes is an arguments object.
fn is_arguments(cx: &mut JSContext, global: HandleObject, code: &str) -> bool {
    evaluate(cx, global, code, |cx, value| {
        rooted!(&in(cx) let object = value.get().to_object());
        // SAFETY: the object is rooted, and the context is not in use during the call.
        unsafe { IsArgumentsObject(object.handle()) }
    })
}

/// An arguments object, which WebDriver writes as a list.
fn arguments_objects(cx: &mut JSContext, global: HandleObject) {
    assert!(is_arguments(
        cx,
        global,
        "(function () { return arguments; })(1, 2)"
    ));
    assert!(is_arguments(
        cx,
        global,
        "(function (a) { 'use strict'; return arguments; })()"
    ));
    assert!(!is_arguments(cx, global, "[1, 2]"));
    assert!(!is_arguments(cx, global, "({length: 2, 0: 1, 1: 2})"));
    assert!(!is_arguments(cx, global, "(function () {})"));
    // An object that only says it is one is not one.
    assert!(!is_arguments(
        cx,
        global,
        "({[Symbol.toStringTag]: 'Arguments'})"
    ));
    assert!(!is_arguments(cx, global, "new Proxy({}, {})"));
}

/// An item by its index, and a method called by its name, as WebDriver calls `toJSON`.
fn elements_and_calls(cx: &mut JSContext, global: HandleObject) {
    evaluate(cx, global, "[10, 'twenty']", |cx, value| {
        rooted!(&in(cx) let array = value.get().to_object());
        rooted!(&in(cx) let mut item = UndefinedValue());
        // SAFETY: the object and the slot are rooted.
        unsafe {
            assert!(JS_GetElement(cx, array.handle(), 0, item.handle_mut()));
            assert_eq!(item.get().to_number(), 10.0);
            assert!(JS_GetElement(cx, array.handle(), 1, item.handle_mut()));
            assert_eq!(text_of(cx, item.get().to_string()), "twenty");
            assert!(JS_GetElement(cx, array.handle(), 2, item.handle_mut()));
            assert!(item.get().is_undefined());
        }
    });

    evaluate(
        cx,
        global,
        "({base: 5, add(n) { return this.base + (n === undefined ? 100 : n); }, \
           fail() { throw new TypeError('no'); }, plain: 1})",
        |cx, value| {
            rooted!(&in(cx) let object = value.get().to_object());
            rooted!(&in(cx) let mut returned = UndefinedValue());
            rooted!(&in(cx) let arguments = vec![Int32Value(3)]);
            // SAFETY: the object, the arguments and the slot are rooted, and the names are C strings.
            unsafe {
                // No argument, and `this` is the object.
                assert!(JS_CallFunctionName(
                    cx,
                    object.handle(),
                    c"add".as_ptr(),
                    &HandleValueArray::empty(),
                    returned.handle_mut(),
                ));
                assert_eq!(returned.get().to_number(), 105.0);
                assert!(JS_CallFunctionName(
                    cx,
                    object.handle(),
                    c"add".as_ptr(),
                    &HandleValueArray::from(&arguments),
                    returned.handle_mut(),
                ));
                assert_eq!(returned.get().to_number(), 8.0);
                // A method that throws, a property that is no function, and no property at all.
                for name in [c"fail", c"plain", c"missing"] {
                    assert!(!JS_CallFunctionName(
                        cx,
                        object.handle(),
                        name.as_ptr(),
                        &HandleValueArray::empty(),
                        returned.handle_mut(),
                    ));
                    assert!(take_exception(cx), "{name:?}");
                }
            }
        },
    );
}

/// The entries of a map, as the console reads them for the developer tools.
fn maps(cx: &mut JSContext, global: HandleObject) {
    evaluate(
        cx,
        global,
        "new Map([[1, 10], [2, 20], [3, 30]])",
        |cx, value| {
            rooted!(&in(cx) let map = value.get().to_object());
            rooted!(&in(cx) let mut iterator = UndefinedValue());
            // SAFETY: the object and the slot are rooted.
            unsafe {
                assert_eq!(MapSize(cx, map.handle()), 3);
                assert!(MapEntries(cx, map.handle(), iterator.handle_mut()));
            }
            let mut entries = Vec::new();
            let walked = for_of(cx, iterator.handle(), |cx, entry| {
                if !entry.is_object() {
                    return Err(().into());
                }
                rooted!(&in(cx) let pair = entry.to_object());
                rooted!(&in(cx) let mut key = UndefinedValue());
                rooted!(&in(cx) let mut value = UndefinedValue());
                // SAFETY: the object and the slots are rooted.
                if !unsafe { JS_GetElement(cx, pair.handle(), 0, key.handle_mut()) } ||
                    !unsafe { JS_GetElement(cx, pair.handle(), 1, value.handle_mut()) }
                {
                    return Err(().into());
                }
                entries.push((key.get().to_number(), value.get().to_number()));
                Ok(ControlFlow::Continue(()))
            });
            assert!(walked.is_ok());
            assert_eq!(entries, [(1.0, 10.0), (2.0, 20.0), (3.0, 30.0)]);
        },
    );
    evaluate(cx, global, "new Map()", |cx, value| {
        rooted!(&in(cx) let map = value.get().to_object());
        // SAFETY: the object is rooted.
        assert_eq!(unsafe { MapSize(cx, map.handle()) }, 0);
    });
}

/// The name and the number of parameters of what `code` makes, which must be a function.
fn function_facts(
    cx: &mut JSContext,
    global: HandleObject,
    code: &str,
) -> (Option<String>, Option<String>, u16) {
    evaluate(cx, global, code, |cx, value| {
        // SAFETY: the value is rooted, and the function and the strings are rooted at once.
        unsafe {
            rooted!(&in(cx) let function = JS_ValueToFunction(cx, value));
            assert!(!function.get().is_null(), "not a function:\n{code}");
            rooted!(&in(cx) let mut name = ptr::null_mut::<JSString>());
            rooted!(&in(cx) let mut display = ptr::null_mut::<JSString>());
            assert!(JS_GetFunctionId(cx, function.handle(), name.handle_mut()));
            assert!(JS_GetFunctionDisplayId(
                cx,
                function.handle(),
                display.handle_mut()
            ));
            let arity = JS_GetFunctionArity(function.get());
            let name = (!name.get().is_null()).then(|| text_of(cx, name.get()));
            let display = (!display.get().is_null()).then(|| text_of(cx, display.get()));
            (name, display, arity)
        }
    })
}

/// A function's names and its number of parameters, which the console gives the developer tools.
fn functions(cx: &mut JSContext, global: HandleObject) {
    assert_eq!(
        function_facts(cx, global, "(function named(a, b) {})"),
        (Some("named".into()), Some("named".into()), 2)
    );
    assert_eq!(
        function_facts(cx, global, "(function () {})"),
        (None, None, 0)
    );

    // A name that the standard infers is the display name on both engines, and SpiderMonkey's first function
    // gives only a name that was written in the function.
    let (name, display, _) = function_facts(cx, global, "var inferred = function () {}; inferred");
    assert_eq!(display.as_deref(), Some("inferred"));
    assert_eq!(name.as_deref(), if BOA { Some("inferred") } else { None });

    // A parameter with a default and a rest parameter: SpiderMonkey counts the parameters that are written
    // (the rest parameter too), and the stand-in gives the function's `length`.
    let (_, _, arity) = function_facts(cx, global, "(function (a, b = 1, ...rest) {})");
    assert_eq!(arity, if BOA { 1 } else { 3 });

    // Not a function: null, and a `TypeError` is pending.
    evaluate(cx, global, "({})", |cx, value| {
        // SAFETY: the value is rooted.
        let function = unsafe { JS_ValueToFunction(cx, value) };
        assert!(function.is_null());
        assert!(take_exception(cx));
    });
}

/// `ToNumber`, which the console's `%d` and `%f` use.
fn numbers(cx: &mut JSContext, global: HandleObject) {
    for (code, number) in [
        ("'12.5'", 12.5),
        ("true", 1.0),
        ("null", 0.0),
        ("({valueOf() { return 7; }})", 7.0),
    ] {
        // SAFETY: the value is rooted.
        let found = evaluate(cx, global, code, |cx, value| unsafe { ToNumber(cx, value) });
        assert_eq!(found, Ok(number), "the number of {code}");
    }
    // SAFETY: the value is rooted.
    let nan = evaluate(cx, global, "'x'", |cx, value| unsafe {
        ToNumber(cx, value)
    });
    assert!(nan.is_ok_and(f64::is_nan));
    evaluate(
        cx,
        global,
        "({valueOf() { throw new RangeError('no'); }})",
        |cx, value| {
            // SAFETY: the value is rooted.
            assert_eq!(unsafe { ToNumber(cx, value) }, Err(()));
            assert!(take_exception(cx));
        },
    );
}

// The three functions of `components/script/dom/html/form_controls/htmlinputelement.rs` that compile and match
// the regular expression of the `pattern` attribute, with the calls that file makes.

const PATTERN_FLAGS: RegExpFlags = RegExpFlags {
    flags_: RegExpFlag_UnicodeSets,
};

/// `check_js_regex_syntax`: whether the pattern by itself is one that the `v` flag allows.
fn check_pattern(cx: &mut JSContext, pattern: &str) -> bool {
    let pattern: Vec<u16> = pattern.encode_utf16().collect();
    rooted!(&in(cx) let mut exception = UndefinedValue());
    // SAFETY: the pointer is that of a vector that is alive, and the slot is rooted.
    let valid = unsafe {
        CheckRegExpSyntax(
            cx,
            pattern.as_ptr(),
            pattern.len(),
            PATTERN_FLAGS,
            exception.handle_mut(),
        )
    };
    assert!(valid, "checking a pattern does not fail");
    // A pattern that is refused is reported in the slot, and nothing is left pending.
    assert!(!take_exception(cx));
    assert!(exception.get().is_undefined() || exception.get().is_object());
    exception.get().is_undefined()
}

/// `compile_pattern`: the regular expression that matches only the whole of a string.
fn compile_pattern(cx: &mut JSContext, pattern: &str, mut out: MutableHandleObject) -> bool {
    if !check_pattern(cx, pattern) {
        return false;
    }
    let pattern: Vec<u16> = format!("^(?:{pattern})$").encode_utf16().collect();
    // SAFETY: the pointer is that of a vector that is alive.
    out.set(unsafe { NewUCRegExpObject(cx, pattern.as_ptr(), pattern.len(), PATTERN_FLAGS) });
    if out.get().is_null() {
        assert!(take_exception(cx));
        return false;
    }
    true
}

/// `matches_js_regex`: whether the regular expression matches the value, and the index after the match.
fn matches(cx: &mut JSContext, regex: HandleObject, value: &str) -> (bool, usize) {
    let mut value: Vec<u16> = value.encode_utf16().collect();
    let mut is_regex = false;
    // SAFETY: the object is rooted.
    assert!(unsafe { ObjectIsRegExp(cx, regex, &mut is_regex) });
    assert!(is_regex);
    rooted!(&in(cx) let mut rval = UndefinedValue());
    let mut index = 0;
    // SAFETY: the object and the slot are rooted, and the pointer is that of a vector that is alive.
    let ok = unsafe {
        ExecuteRegExpNoStatics(
            cx,
            regex,
            value.as_mut_ptr(),
            value.len(),
            &mut index,
            true,
            rval.handle_mut(),
        )
    };
    assert!(ok, "matching does not fail");
    assert!(rval.get().is_null() || rval.get().is_boolean());
    (!rval.get().is_null(), index)
}

/// Whether `value` is the whole of a match of `pattern`, as the `pattern` attribute asks.
fn pattern_matches(cx: &mut JSContext, pattern: &str, value: &str) -> bool {
    rooted!(&in(cx) let mut regex = ptr::null_mut::<JSObject>());
    assert!(
        compile_pattern(cx, pattern, regex.handle_mut()),
        "{pattern}"
    );
    let (matched, index) = matches(cx, regex.handle(), value);
    if matched {
        // The whole value was matched, so the index after the match is its length in code units.
        assert_eq!(index, value.encode_utf16().count());
    }
    matched
}

/// The test of the `pattern` attribute's regular expression: compiled with the `v` flag, anchored at both ends.
fn patterns(cx: &mut JSContext, global: HandleObject) {
    // The whole value must match, not a part of it.
    assert!(pattern_matches(cx, "[0-9]{3}", "123"));
    assert!(!pattern_matches(cx, "[0-9]{3}", "1234"));
    assert!(!pattern_matches(cx, "[0-9]{3}", "12a"));
    assert!(!pattern_matches(cx, "[0-9]{3}", ""));
    // An alternative is inside the anchors: without the group, `a|b` anchored would match "ab...".
    assert!(pattern_matches(cx, "a|b", "b"));
    assert!(!pattern_matches(cx, "a|b", "ab"));
    assert!(pattern_matches(cx, "", ""));

    // The `v` flag is on. A character outside the first plane is one character and not two code units; a
    // property of Unicode is known; and the set operations that only `v` has work.
    assert!(pattern_matches(cx, ".", "\u{1F600}"));
    assert!(pattern_matches(cx, r"\p{Lu}+", "\u{c9}A"));
    assert!(!pattern_matches(cx, r"\p{Lu}+", "a"));
    assert!(pattern_matches(cx, r"[\p{L}--[a-z]]+", "ABC\u{e9}"));
    assert!(!pattern_matches(cx, r"[\p{L}--[a-z]]+", "ABc"));
    assert!(pattern_matches(cx, "[[a-z]&&[aeiou]]+", "aei"));
    assert!(!pattern_matches(cx, "[[a-z]&&[aeiou]]+", "abe"));

    // A pattern that is not one: the check says so, nothing is pending, and no object is made.
    for refused in ["[a-z", "(", "a**", r"\p{NoSuchProperty}"] {
        assert!(!check_pattern(cx, refused), "{refused} is not a pattern");
        rooted!(&in(cx) let mut regex = ptr::null_mut::<JSObject>());
        assert!(!compile_pattern(cx, refused, regex.handle_mut()));
        assert!(regex.get().is_null());
    }
    // Patterns without the `v` flag that are errors with it.
    let strict = ["a{", "[(]", r"\-", "]", "a{1"];
    let accepted: Vec<&str> = strict
        .into_iter()
        .filter(|pattern| check_pattern(cx, pattern))
        .collect();
    assert!(
        accepted.is_empty(),
        "accepted with the v flag: {accepted:?}"
    );
    // A pattern that is one only once it is wrapped (`)(?:` closes the group and opens another) is refused by
    // the check of the pattern by itself.
    assert!(!check_pattern(cx, ")(?:"));

    // The match is the engine's own: an `exec` that script put on the prototype is not called.
    evaluate(
        cx,
        global,
        "var kept = RegExp.prototype.exec; RegExp.prototype.exec = function () { throw 1; }; 0",
        |_, _| {},
    );
    assert!(pattern_matches(cx, "[a-c]+", "abc"));
    assert!(!pattern_matches(cx, "[a-c]+", "abd"));
    evaluate(cx, global, "RegExp.prototype.exec = kept; 0", |_, _| {});

    // The page does not see this match in `RegExp.$1`.
    evaluate(cx, global, "/(x)/.exec('x'); 0", |_, _| {});
    assert!(pattern_matches(cx, "(y)", "y"));
    assert_eq!(stringify(cx, global, "RegExp.$1").as_deref(), Some("\"x\""));

    // The array of a match, when it is asked for, and an object that is no regular expression.
    rooted!(&in(cx) let mut regex = ptr::null_mut::<JSObject>());
    assert!(compile_pattern(cx, "(a)(b)?", regex.handle_mut()));
    let text: Vec<u16> = "a".encode_utf16().collect();
    rooted!(&in(cx) let mut found = UndefinedValue());
    let mut index = 0;
    // SAFETY: the objects and the slots are rooted, and the pointer is that of a vector that is alive.
    unsafe {
        assert!(ExecuteRegExpNoStatics(
            cx,
            regex.handle(),
            text.as_ptr(),
            text.len(),
            &mut index,
            false,
            found.handle_mut(),
        ));
        assert_eq!(index, 1);
        assert!(found.get().is_object());
        rooted!(&in(cx) let groups = found.get().to_object());
        rooted!(&in(cx) let mut group = UndefinedValue());
        assert!(JS_GetElement(cx, groups.handle(), 1, group.handle_mut()));
        assert_eq!(text_of(cx, group.get().to_string()), "a");
        assert!(JS_GetElement(cx, groups.handle(), 2, group.handle_mut()));
        assert!(group.get().is_undefined());

        rooted!(&in(cx) let plain = JS_NewPlainObject(cx));
        let mut is_regex = true;
        assert!(ObjectIsRegExp(cx, plain.handle(), &mut is_regex));
        assert!(!is_regex);
    }
}

/// The test of the dates of `valueAsDate`: `GetValueAsDate` makes a `Date` of the milliseconds since the epoch
/// (`ClippedTime`), and `SetValueAsDate` asks whether the object is a date and reads its milliseconds.
fn dates(cx: &mut JSContext, global: HandleObject) {
    /// 19 December 2026, 00:00 UTC.
    const DAY: f64 = 1_797_638_400_000.0;

    // What `GetValueAsDate` returns is a `Date` that script reads the same time from.
    // SAFETY: the object is rooted at once.
    rooted!(&in(cx) let date = unsafe { NewDateObject(cx, ClippedTime { t: DAY }) });
    assert!(!date.get().is_null());
    rooted!(&in(cx) let mut text = UndefinedValue());
    // SAFETY: the object and the slot are rooted.
    unsafe {
        assert!(JS_CallFunctionName(
            cx,
            date.handle(),
            c"toISOString".as_ptr(),
            &HandleValueArray::empty(),
            text.handle_mut(),
        ));
    }
    assert_eq!(
        text_of(cx, text.get().to_string()),
        "2026-12-19T00:00:00.000Z"
    );
    // SAFETY: as above.
    unsafe {
        assert!(JS_CallFunctionName(
            cx,
            date.handle(),
            c"getTime".as_ptr(),
            &HandleValueArray::empty(),
            text.handle_mut(),
        ));
    }
    assert_eq!(text.get().to_number(), DAY);

    // What `SetValueAsDate` is given: a `Date` of script, with its milliseconds; an invalid date, whose time is
    // not finite; and an object that is no date.
    let read = |cx: &mut JSContext, code: &str| {
        evaluate(cx, global, code, |cx, value| {
            rooted!(&in(cx) let object = value.get().to_object());
            let mut is_date = false;
            let mut msecs = 0.0;
            // SAFETY: the object is rooted.
            unsafe {
                assert!(ObjectIsDate(cx, object.handle(), &mut is_date));
                if !is_date {
                    return None;
                }
                assert!(DateGetMsecSinceEpoch(cx, object.handle(), &mut msecs));
            }
            Some(msecs)
        })
    };
    assert_eq!(read(cx, "new Date(Date.UTC(2026, 11, 19))"), Some(DAY));
    assert_eq!(
        read(cx, "new Date('1970-01-02T00:00:00Z')"),
        Some(86_400_000.0)
    );
    assert_eq!(read(cx, "new Date(-1)"), Some(-1.0));
    assert!(read(cx, "new Date(NaN)").is_some_and(f64::is_nan));
    assert!(read(cx, "new Date('not a date')").is_some_and(f64::is_nan));
    assert_eq!(read(cx, "({getTime() { return 1; }})"), None);
    assert_eq!(read(cx, "Object.create(Date.prototype)"), None);
    assert_eq!(read(cx, "[]"), None);
}

/// A struct that holds a value of the engine, as a promise handler of `script` does.
struct Handler {
    tag: i32,
    value: Heap<JSVal>,
}

// SAFETY: `trace` reports the one field that holds something of the engine.
unsafe impl Trace for Handler {
    js::custom_trace!(this, mark, {
        mark(&this.value);
    });
}

js::impl_finalize!(Handler);

impl Rootable for Handler {}

/// What `fetch/body.rs` does with the context and with a rooting slot.
fn slots_and_realms(cx: &mut JSContext) {
    // A slot of an `Option` is emptied in place, which is how `script` hands a rooted handler on.
    rooted!(&in(cx) let mut slot = Some(Handler { tag: 7, value: Heap::default() }));
    assert!(slot.is_some());
    assert!(
        slot.iter()
            .all(|handler| handler.value.get().is_undefined())
    );
    let taken = slot.take().map(Box::new);
    assert!(slot.is_none());
    assert_eq!(taken.map(|handler| handler.tag), Some(7));
    assert!(slot.take().is_none());

    // The current realm borrows the context until its last use, not until the end of the scope.
    let realm = CurrentRealm::assert(cx);
    let global = realm.global().get();
    assert!(!global.is_null());
    // SAFETY: a live context.
    assert!(!unsafe { JS_IsExceptionPending(cx) });
}

fn names(cx: &mut JSContext) {
    let current = CurrentRealm::assert(cx).global().get();
    rooted!(&in(cx) let global = current);
    json(cx, global.handle());
    strings(cx, global.handle());
    sources(cx, global.handle());
    classes(cx, global.handle());
    arguments_objects(cx, global.handle());
    elements_and_calls(cx, global.handle());
    maps(cx, global.handle());
    functions(cx, global.handle());
    numbers(cx, global.handle());
    patterns(cx, global.handle());
    dates(cx, global.handle());
    slots_and_realms(cx);
}

#[test]
fn the_names_of_json_the_console_form_controls_and_webdriver() {
    preck_js_check::run(names);
}
