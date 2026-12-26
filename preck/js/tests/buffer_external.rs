// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What `preck/js-check/tests/buffer_names.rs` cannot ask on both engines about buffers over memory of the
//! caller: null contents, which SpiderMonkey does not accept at all, and a buffer with a detach key, which
//! only Boa's own API makes here (WebAssembly's memory is such a buffer).

#![cfg(feature = "boa")]

use std::ffi::c_void;
use std::ptr::{self, NonNull};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock, mpsc};

use boa_engine::object::JsObject;
use boa_engine::object::builtins::JsArrayBuffer;
use boa_engine::{JsValue, js_string};
use js::context::JSContext;
use js::dom::testing;
use js::jsapi::{GetArrayBufferByteLength, JSObject};
use js::jsval::UndefinedValue;
use js::rust::wrappers2::{
    DetachArrayBuffer, HasDefinedArrayBufferDetachKey, JS_ClearPendingException,
    JS_GetPendingException, JS_IsExceptionPending, NewExternalArrayBuffer,
    StealArrayBufferContents,
};
use js::rust::{JSEngine, JSEngineHandle, Runtime};
use js::{interop, rooted};

/// The engine is made once in a process, on a thread that keeps it for as long as the process lives.
fn engine_handle() -> JSEngineHandle {
    static ENGINE: OnceLock<Mutex<JSEngineHandle>> = OnceLock::new();
    ENGINE
        .get_or_init(|| {
            let (sender, receiver) = mpsc::channel();
            std::thread::spawn(move || {
                let engine = JSEngine::init().expect("the engine starts once");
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

/// Runs `test` on a thread of its own with a runtime.
#[track_caller]
fn with_runtime(test: impl FnOnce(&mut JSContext) + Send + 'static) {
    testing::on_a_thread_of_its_own(move || {
        let mut runtime = Runtime::new(engine_handle());
        test(runtime.cx());
        drop(runtime);
    });
}

/// The `name` of the pending exception, which is cleared.
fn thrown(cx: &mut JSContext) -> String {
    rooted!(&in(cx) let mut value = UndefinedValue());
    // SAFETY: a live context and a rooted slot.
    assert!(unsafe { JS_GetPendingException(cx, value.handle_mut()) });
    // SAFETY: a live context.
    unsafe { JS_ClearPendingException(cx) };
    let error = NonNull::new(value.to_object()).expect("an error object");
    // SAFETY: rooted in `value`.
    let error = unsafe { interop::pointer_to_object(error) };
    let context = interop::context(cx);
    let name = error.get(js_string!("name"), context).expect("a name");
    name.to_string(context)
        .expect("a string")
        .to_std_string_escaped()
}

#[test]
fn null_contents_are_refused_and_given_back_once() {
    with_runtime(|cx| {
        static FREED: AtomicUsize = AtomicUsize::new(0);
        unsafe extern "C" fn free(_: *mut c_void, _: *mut c_void) {
            FREED.fetch_add(1, Ordering::SeqCst);
        }

        // SAFETY: there is no memory to keep valid.
        let buffer =
            unsafe { NewExternalArrayBuffer(cx, 8, ptr::null_mut(), Some(free), ptr::null_mut()) };
        assert!(buffer.is_null());
        assert_eq!(FREED.load(Ordering::SeqCst), 1);
        assert_eq!(thrown(cx), "TypeError");
    });
}

#[test]
fn a_buffer_with_a_detach_key_says_so_and_cannot_be_transferred() {
    with_runtime(|cx| {
        static FREED: AtomicUsize = AtomicUsize::new(0);

        let memory = Box::into_raw(Box::new(0_u64));
        let start = NonNull::new(memory.cast::<u8>()).expect("a box");
        let release = move || {
            FREED.fetch_add(1, Ordering::SeqCst);
            // SAFETY: the box above, given back once.
            drop(unsafe { Box::from_raw(memory) });
        };
        let key = JsValue::from(js_string!("the host's"));
        // SAFETY: eight bytes that live until `release`.
        let made = unsafe {
            JsArrayBuffer::from_foreign(start, 8, release, key.clone(), interop::context(cx))
        }
        .expect("a buffer");
        let object = interop::object_to_pointer(cx, &JsObject::from(made.clone()));
        rooted!(&in(cx) let buffer: *mut JSObject = object);

        let mut defined = false;
        // SAFETY: a live object and a writable `bool`.
        assert!(unsafe { HasDefinedArrayBufferDetachKey(cx, buffer.handle(), &mut defined) });
        assert!(defined);

        // What `transfer_array_buffer` of the DOM calls: both refuse, and the buffer stays.
        // SAFETY: a live context and object.
        assert!(unsafe { StealArrayBufferContents(cx, buffer.handle()) }.is_null());
        assert_eq!(thrown(cx), "TypeError");
        // SAFETY: as above.
        assert!(!unsafe { DetachArrayBuffer(cx, buffer.handle()) });
        assert_eq!(thrown(cx), "TypeError");
        // SAFETY: a live context.
        assert!(!unsafe { JS_IsExceptionPending(cx) });
        // SAFETY: a live object.
        assert_eq!(unsafe { GetArrayBufferByteLength(buffer.get()) }, 8);
        assert_eq!(FREED.load(Ordering::SeqCst), 0);

        made.discard(&key).expect("the key");
        assert_eq!(FREED.load(Ordering::SeqCst), 1);
        // SAFETY: a live object and a writable `bool`.
        assert!(unsafe { HasDefinedArrayBufferDetachKey(cx, buffer.handle(), &mut defined) });
        assert!(!defined);
    });
}
