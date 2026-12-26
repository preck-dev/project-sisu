/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! `compileStreaming` and `instantiateStreaming`. The whole body is read before it is compiled.
//!
//! <https://webassembly.github.io/spec/web-api/#compile-a-potential-webassembly-response>

use js::context::JSContext;
use js::conversions::FromJSValConvertible;
use js::realm::CurrentRealm;
use js::rust::HandleValue;
use js::wasm;
use script_bindings::buffer_source::get_buffer_source_copy;
use script_bindings::str::ByteString;

use crate::dom::bindings::codegen::Bindings::HeadersBinding::HeadersMethods;
use crate::dom::bindings::codegen::Bindings::ResponseBinding::{ResponseMethods, ResponseType};
use crate::dom::bindings::codegen::UnionTypes::ArrayBufferViewOrArrayBuffer;
use crate::dom::bindings::conversions::root_from_handlevalue;
use crate::dom::bindings::error::{Error, Fallible};
use crate::dom::bindings::reflector::DomGlobal;
use crate::dom::bindings::root::DomRoot;
use crate::dom::fetch::response::Response;
use crate::dom::globalscope::GlobalScope;
use crate::dom::module::{self, Module};
use crate::dom::promise::{Promise, RootedPromise, TracedPromise};
use crate::dom::promisenativehandler::{Callback, PromiseNativeHandler};
use crate::fetch::body::{BodyType, consume_body};
use crate::realms::enter_auto_realm;

/// What the promise of a compile is resolved with.
#[derive(Clone, JSTraceable, MallocSizeOf)]
pub(crate) enum Wanted {
    /// The `Module`, for `compileStreaming`.
    Module,
    /// Nothing: the module is put where `instantiateStreaming` looks for it.
    Slot(
        #[no_trace]
        #[ignore_malloc_size_of = "Wasmtime's"]
        wasm::Compiled,
    ),
}

/// A promise that is resolved once the `Response` that `source` gives has been compiled.
pub(crate) fn compile_response(
    cx: &mut JSContext,
    global: &GlobalScope,
    source: &Promise,
    wanted: Wanted,
) -> RootedPromise {
    let promise = Promise::new(cx, global);
    let handler = PromiseNativeHandler::new(
        cx,
        global,
        Some(Box::new(ResponseArrived {
            promise: promise.to_traced(),
            wanted,
        })),
        Some(Box::new(Rejected(promise.to_traced()))),
    );
    let mut realm = enter_auto_realm(cx, global);
    source.append_native_handler(&mut realm.current_realm(), &handler);
    promise
}

/// The `Response` that a value is, if its body may be compiled.
fn response_to_compile(cx: &mut JSContext, value: HandleValue) -> Fallible<DomRoot<Response>> {
    let type_error = |message: &std::ffi::CStr| Error::Type(message.to_owned());
    let response = root_from_handlevalue::<Response>(cx, value)
        .map_err(|()| type_error(c"the source is not a Response"))?;
    // The essence alone: a parameter, or a second header, is refused.
    let content_type = response
        .Headers(cx)
        .Get(ByteString::new(b"Content-Type".to_vec()))?;
    if !content_type.is_some_and(|value| value.to_lower().as_str() == Some("application/wasm")) {
        return Err(type_error(c"the response is not application/wasm"));
    }
    if !matches!(
        response.Type(),
        ResponseType::Basic | ResponseType::Cors | ResponseType::Default
    ) {
        return Err(type_error(c"the response is of another origin"));
    }
    if !response.Ok() {
        return Err(type_error(c"the response does not have an ok status"));
    }
    Ok(response)
}

/// `source` has been fulfilled: its body is read.
#[derive(JSTraceable, MallocSizeOf)]
#[cfg_attr(crown, crown::unrooted_must_root_lint::must_root)]
struct ResponseArrived {
    promise: TracedPromise,
    wanted: Wanted,
}

impl Callback for ResponseArrived {
    fn callback(&self, cx: &mut CurrentRealm, value: HandleValue) {
        let response = match response_to_compile(cx, value) {
            Ok(response) => response,
            Err(error) => return self.promise.reject_error(cx, error),
        };
        let body = consume_body(cx, &*response, BodyType::ArrayBuffer);
        let global = self.promise.global();
        let handler = PromiseNativeHandler::new(
            cx,
            &global,
            Some(Box::new(BodyRead {
                promise: self.promise.clone(),
                wanted: self.wanted.clone(),
            })),
            Some(Box::new(Rejected(self.promise.clone()))),
        );
        let mut realm = enter_auto_realm(cx, &*global);
        body.append_native_handler(&mut realm.current_realm(), &handler);
    }
}

/// The body has been read: it is compiled.
#[derive(JSTraceable, MallocSizeOf)]
#[cfg_attr(crown, crown::unrooted_must_root_lint::must_root)]
struct BodyRead {
    promise: TracedPromise,
    wanted: Wanted,
}

impl Callback for BodyRead {
    fn callback(&self, cx: &mut CurrentRealm, value: HandleValue) {
        // A page that has put a `then` on `Object.prototype` may give anything here.
        let bytes = match ArrayBufferViewOrArrayBuffer::from_jsval(cx, value, ()) {
            Ok(result) => result
                .get_success_value()
                .map(|source| get_buffer_source_copy(source.into())),
            Err(()) => return self.promise.reject_error(cx, Error::JSFailed),
        };
        let Some(bytes) = bytes else {
            let error = Error::Type(c"the body is not a buffer".to_owned());
            return self.promise.reject_error(cx, error);
        };
        let global = self.promise.global();
        let mut realm = enter_auto_realm(cx, &*global);
        let cx = &mut realm.current_realm();
        let promise = self.promise.root(cx);
        let wanted = self.wanted.clone();
        let then = move |cx: &mut JSContext, promise: &Promise, compiled: wasm::Module| match wanted
        {
            Wanted::Module => {
                let module = Module::new(cx, &promise.global(), None, compiled);
                promise.resolve_native(cx, &module);
            },
            Wanted::Slot(slot) => {
                let _ = slot.set(compiled);
                promise.resolve_native(cx, &());
            },
        };
        if let Err(error) = module::compile_into(cx, &global, bytes, &promise, then) {
            promise.reject_error(cx, error);
        }
    }
}

/// `source`, or the reading of its body, was rejected: so is the promise, with the same reason.
#[derive(JSTraceable, MallocSizeOf)]
#[cfg_attr(crown, crown::unrooted_must_root_lint::must_root)]
struct Rejected(TracedPromise);

impl Callback for Rejected {
    fn callback(&self, cx: &mut CurrentRealm, reason: HandleValue) {
        self.0.reject_native(cx, &reason);
    }
}
