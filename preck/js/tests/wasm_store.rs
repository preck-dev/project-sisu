// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A realm has no WebAssembly store until it needs one (issue #2536).

#![cfg(all(
    feature = "boa",
    not(feature = "spidermonkey"),
    target_pointer_width = "64"
))]

mod wasm_common;

use std::ptr;

use boa_engine::{Context, JsValue, Source};
use js::context::in_native_function;
use js::dom::install_world;
use js::dom::interface::create_namespace_object;
use js::jsapi::OnNewGlobalHookOption;
use js::realm::AutoRealm;
use js::rust::wrappers2::JS_NewGlobalObject;
use js::rust::{JSEngine, RealmOptions, Runtime, SIMPLE_GLOBAL_CLASS};
use js::{rooted, wasm};
use wasm_common::*;

#[track_caller]
fn check(context: &mut Context, script: &str) {
    let value = context
        .eval(Source::from_bytes(script))
        .expect("the script runs");
    assert_eq!(value, JsValue::from(true), "{script}");
}

fn stores(context: &mut Context) -> usize {
    in_native_function(context, wasm::stores).expect("nothing is thrown")
}

#[test]
fn a_store_is_made_at_the_first_memory_and_not_with_the_namespace() {
    let engine = JSEngine::init().expect("the engine starts once in a process");
    let mut runtime = Runtime::new(engine.handle());
    let cx = runtime.cx();
    let options = RealmOptions::default();
    // SAFETY: the class and the options outlive the call.
    let global = unsafe {
        JS_NewGlobalObject(
            cx,
            &SIMPLE_GLOBAL_CLASS,
            ptr::null_mut(),
            OnNewGlobalHookOption::FireOnNewGlobalHook,
            &*options,
        )
    };
    rooted!(&in(cx) let global = global);
    let mut realm = AutoRealm::new_from_handle(cx, global.handle());
    install_world(js::interop::context(&mut realm), 0);
    let global_object = js::interop::context(&mut realm).global_object();
    create_namespace_object(&mut realm, &global_object, "WebAssembly", 1, &[], &[]);
    wasm::define_namespace_errors(&mut realm, 1);
    let context = js::interop::context(&mut realm);

    check(
        context,
        "Object.getOwnPropertyNames(WebAssembly).join() === 'CompileError,LinkError,RuntimeError'",
    );
    check(
        context,
        "var error = new WebAssembly.CompileError('no'); \
         error instanceof WebAssembly.CompileError && error instanceof Error && \
         WebAssembly.LinkError('a').message === 'a'",
    );
    // An error that the browser throws needs none either.
    let thrown = in_native_function(context, |cx| wasm::throw_compile_error(cx, "no module"));
    assert!(thrown.is_err(), "an error is pending");
    assert_eq!(stores(context), 0);

    for _ in 0..2 {
        in_native_function(context, |cx| {
            wasm::memory_new(cx, 1, None).expect("a memory of one page");
        })
        .expect("nothing is thrown");
        assert_eq!(stores(context), 1);
    }
    // What the store throws is of the types that the namespace has had from the beginning.
    set_up(context);
    declare(context, "M", &Builder::default().import("f", &[], &[]));
    check(
        context,
        "var linked; try { instantiate(M, { env: { f: 1 } }) } catch (e) { linked = e } \
         linked instanceof WebAssembly.LinkError",
    );
    assert_eq!(stores(context), 1);
}
