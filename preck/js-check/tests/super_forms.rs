// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `super` reads the parent's prototype, or its statics, also in the initializer of a field and in private
//! members, on both engines (issue #1920).
//!
//! Boa read the parent itself in an instance field, so its statics: `super.m.bind(this)` threw `cannot convert
//! 'null' or 'undefined' to object`, which a script of a real site met. Private accessors and static private
//! methods read from `this`. The fork's topics are `field-super` and `private-super`.

use std::ffi::CString;

use js::context::JSContext;
use js::jsval::UndefinedValue;
use js::realm::CurrentRealm;
use js::rooted;
use js::rust::{CompileOptionsWrapper, HandleObject, evaluate_script};

/// A parent whose prototype and statics have members of the same names, so that reading the wrong one shows.
const PARENT: &str = "class A { m() { return 'A.m'; } get g() { return 'A.g'; } \
    static m() { return 'static A.m'; } static s() { return 'A.s'; } }";

/// Each is true of an engine that reads `super` as the specification says.
const CASES: &[&str] = &[
    // The smallest script of the issue: a bound method of the parent, kept in a field.
    "new (class extends A { f = (() => super.m.bind(this))(); })().f() === 'A.m'",
    "new (class extends A { f = () => super.m(); })().f() === 'A.m'",
    "new (class extends A { f = super.m(); })().f === 'A.m'",
    "new (class extends A { f = (() => super.g)(); })().f === 'A.g'",
    "new (class extends A { f = (() => (() => super.m())())(); })().f === 'A.m'",
    "new (class extends A { f = eval('super.m()'); })().f === 'A.m'",
    "new (class extends A { f = (() => eval('super.m()'))(); })().f === 'A.m'",
    // A static field reads the parent's statics.
    "(class extends A { static f = (() => super.s())(); }).f === 'A.s'",
    // Private accessors and static private methods, in a class that has an `m` of its own.
    "new (class extends A { m() {} get #p() { return super.m(); } q() { return this.#p; } })().q() \
        === 'A.m'",
    "new (class extends A { m() {} set #p(v) { this.v = super.m(); } \
        q() { this.#p = 0; return this.v; } })().q() === 'A.m'",
    "(class extends A { static m() {} static get #p() { return super.m(); } \
        static q() { return this.#p; } }).q() === 'static A.m'",
    "(class B extends A { static m() {} static set #p(v) { B.v = super.m(); } \
        static q() { B.#p = 0; return B.v; } }).q() === 'static A.m'",
    "(class extends A { static m() {} static #n() { return super.m(); } \
        static q() { return this.#n(); } }).q() === 'static A.m'",
];

fn is_true(cx: &mut JSContext, global: HandleObject, code: &str) -> bool {
    rooted!(&in(cx) let mut value = UndefinedValue());
    let options = CompileOptionsWrapper::new(cx, CString::new("super").expect("no nul"), 1);
    if evaluate_script(cx, global, code, value.handle_mut(), options).is_err() {
        // SAFETY: a live context; the error is not wanted.
        unsafe { js::rust::wrappers2::JS_ClearPendingException(cx) };
        return false;
    }
    let value = value.get();
    value.is_boolean() && value.to_boolean()
}

fn super_in_fields(cx: &mut JSContext) {
    let current = CurrentRealm::assert(cx).global().get();
    rooted!(&in(cx) let global = current);
    let failed: Vec<&str> = CASES
        .iter()
        .copied()
        // A block of its own, so that the class can be declared again.
        .filter(|case| !is_true(cx, global.handle(), &format!("{{ {PARENT} ({case}) }}")))
        .collect();
    assert!(failed.is_empty(), "{failed:#?}");
}

#[test]
fn super_in_a_field_initializer_reads_the_parent_prototype() {
    preck_js_check::run(super_in_fields);
}
