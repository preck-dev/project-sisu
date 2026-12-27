// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Bytes that are taken out of an `ArrayBuffer` and given to a new one, as a byte stream does with its
//! reader's buffer several times at every read, do not bring a garbage collection (issue #1893): with a
//! buffer of 27 MB each move ran a whole one, and the read took 30 s in place of 1.5.

#![cfg(feature = "boa")]

use boa_engine::gc::control;
use js::dom::testing;
use js::jsapi::GetArrayBufferByteLength;
use js::rooted;
use js::rust::wrappers2::{NewArrayBuffer, NewArrayBufferWithContents, StealArrayBufferContents};
use js::rust::{JSEngine, Runtime};

/// More than the collector's first threshold (16 MiB), so that one report of it is a collection.
const LENGTH: usize = 20 << 20;
const MOVES: usize = 100;

#[test]
#[cfg_attr(
    feature = "gc-stress",
    ignore = "counts collections, and there every allocation runs one"
)]
fn moving_a_large_buffer_does_not_collect() {
    testing::on_a_thread_of_its_own(|| {
        let engine = JSEngine::init().expect("the engine starts once");
        let mut runtime = Runtime::new(engine.handle());
        let cx = runtime.cx();

        // SAFETY: a live context; the result is rooted at once.
        rooted!(&in(cx) let mut buffer = unsafe { NewArrayBuffer(cx, LENGTH) });
        assert!(!buffer.is_null());
        let before = control::collections();
        for _ in 0..MOVES {
            // SAFETY: the buffer is rooted, and its contents are passed on once, with their length.
            unsafe {
                let contents = StealArrayBufferContents(cx, buffer.handle());
                assert!(!contents.is_null());
                buffer.set(NewArrayBufferWithContents(cx, LENGTH, contents));
            }
            assert!(!buffer.is_null());
        }
        // SAFETY: a rooted buffer.
        assert_eq!(
            unsafe { GetArrayBufferByteLength(buffer.get()) },
            LENGTH,
            "the bytes moved with the buffer"
        );
        // One for the report of `NewArrayBuffer`, at the first allocation after it.
        let collections = control::collections() - before;
        assert!(
            collections <= 1,
            "{collections} collections in {MOVES} moves"
        );

        drop(runtime);
        drop(engine);
    });
}
