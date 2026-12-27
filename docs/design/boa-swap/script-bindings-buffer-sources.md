<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Buffer sources on Boa

Issue 19 of [milestone 3](milestone-3.md) (step e). `ArrayBuffer`, the views over it and the typed arrays, in the signatures of WebIDL: to and from script, with what Boa's array buffers own and nothing more. This page says what is written, the rules for a borrow of the bytes (the part of the issue that a reader must be able to check), where the stand-in differs from `mozjs`, and what the tests cover. Buffers over memory that Boa does not own came with milestone 6a.

## What is written

`script_bindings/buffer_source.rs` (1,000 lines, 39 of its 50 names missing on Boa) is **one file on both engines** now: the Boa copy that had only the names (`boa/buffer_source.rs`) is gone, and `lib.rs` has one `pub mod buffer_source;`. It is written over `js::typedarray`, which is `mozjs::typedarray` on SpiderMonkey and `preck/js/src/boa/typedarray.rs` on Boa, with the same names:

| Name | Where on Boa |
| --- | --- |
| `TypedArray<T, S>`, `CreateWith`, `JSObjectStorage`, the element types (`Uint8`, `Float32`, `ArrayBufferU8`, `ArrayBufferViewU8`, …), `array_alias!`, the aliases (`Uint8Array`, `HeapArrayBuffer`, …), `typedarray!` | `preck/js/src/boa/typedarray.rs` |
| `IsArrayBufferObject`, `IsDetachedArrayBufferObject`, `GetArrayBufferByteLength`, `JS_Is…ViewObject`, `JS_GetTypedArrayLength`, `JS_GetArrayBufferView…`, `NewArrayBuffer`, `NewArrayBufferWithContents`, `StealArrayBufferContents`, `DetachArrayBuffer`, `ArrayBufferClone`, `ArrayBufferCopyData`, `HasDefinedArrayBufferDetachKey`, `JS_New<Kind>ArrayWithBuffer`, `JS_NewDataView` | `preck/js/src/boa/buffers.rs`, at their `mozjs` paths (`js::jsapi`, `js::rust::wrappers2`) |
| `DerefMut` for the guard of a typed array in `CustomAutoRooter` | `preck/js/src/boa/custom.rs` (`mozjs` has it) |
| `Handle::from_raw` of a handle (the identity) | `preck/js/src/boa/gc.rs`, so that `buffer_source.rs` compiles on both |

The back end (`codegen/boa.py`) writes what it wrote for SpiderMonkey: a buffer source in an argument is `typedarray::X::from(…)` and `auto_root!`, in a result a `RootedTraceableBox<HeapX>`. Nothing in the generated text differs between the engines. The buffers and unions that waited for issue 19 (`ArrayBufferViewOrArrayBuffer` and the dictionaries with a typed-array member) are written, and so are the members whose only wait was this issue.

**No change to the Boa fork.** The bytes of a Boa buffer are reached through `&mut Context` (the fork gives a typed array's buffer only so); `with_thread_context` (`context.rs`) lends the thread's context for that, to the functions that hold a `&NoGC`.

## The rules for a borrow

The bytes of a buffer are in a block that **moves** when script resizes the buffer and is **freed** when script detaches it. A slice that points into it is good only while neither can happen, and either can happen whenever script runs, which any call that takes `&mut JSContext` may do. So:

1. **A slice lives as long as a `&NoGC`, and no longer.** `as_slice_safe(&self, &'a NoGC) -> Option<&'a [T]>` and `as_mut_slice_safe` are the only functions that give a slice that the compiler checks. `cx.no_gc()` borrows the context, so every call that takes `&mut JSContext` is refused while the slice is in use. The unsafe `as_slice` and `as_mut_slice` keep the same rule in the caller's hands.
2. **Nothing is cached.** The pointer and the length are found again at each call. (`mozjs`'s `TypedArray` keeps them in a `Cell` from the first look: the test in `buffer_names.rs` shows that on SpiderMonkey an array made before a detach still gives its bytes after it, and the stand-in does not.)
3. **A buffer that is detached has no bytes.** `to_vec` and the slices give `None`, `len()` is 0, and the functions of `buffer_source.rs` that copy (`get_buffer_source_copy`, `get_buffer_source_slice`) give an empty `Vec` or slice. A view over a detached buffer is a view with nothing in it: the conversion of an argument succeeds and the method sees an empty view, as the standard's "get a copy of the buffer source" step has it. No `TypeError` is thrown by the conversion, which is what SpiderMonkey does too.
4. **A view that is out of bounds has no bytes either.** A fixed-length view over a resizable buffer that was made smaller than the view reads as length 0 until the buffer is made large enough again; a length-tracking view follows the buffer. This is read at each call (rule 2).
5. **A view over a `SharedArrayBuffer` is not accepted when a value is converted** (`TypedArray::from` gives `Err`, and the argument is a `TypeError`), because none of the types of the generator is `[AllowShared]`. This is the one place where the stand-in is stricter than `mozjs`, whose functions that read the bytes `assert!(!shared)` (the source of `mozjs` 0.28, `typedarray.rs`), so a view that script passes in a `SharedArrayBuffer` panics there and is a `TypeError` here.
6. **What a method keeps is a `Heap`.** A `HeapArrayBuffer…` in a field is traced by the collector (`Trace`), and the bytes stay where the buffer is, not where a slice was.
7. **The context is lent, not owned.** `with_thread_context` hands `&mut Context` to a function that reads the bytes, only for a caller that holds a `&NoGC`; nothing in it can run script, and the body must not make a `JSContext`. Its safety argument is in its documentation.

### How each rule is tested

| Rule | Test |
| --- | --- |
| 1 | `preck/js-check/src/lib.rs`, `borrow_rules`: a program that uses a slice after a call that takes `&mut JSContext` must not compile (`compile_fail,E0502`), the same program with the two lines in the other order compiles, and a slice cannot be returned past the `&NoGC` (`E0515`). Doc tests, both engines. |
| 2, 3 | `preck/js-check/tests/buffer_names.rs` (both engines: a buffer is detached with `DetachArrayBuffer`, and an array made after it has no bytes; the array made before it is not asked, because `mozjs` caches); `generator_tests/buffers.rs` `a_buffer_that_is_detached_has_no_bytes_and_a_view_over_it_is_empty` (`transfer`, `take`, `fill`, `byteLength`, `bytes` on a detached buffer and a view over it). |
| 4 | `generator_tests/buffers.rs` `a_resizable_buffer_is_read_at_the_size_it_has_at_the_call`. |
| 5 | `generator_tests/buffers.rs` (`take`, `bytes`, `fill` with a `SharedArrayBuffer` and a view over one are a `TypeError`), `generator_tests/unions.rs` (a shared buffer is the string of a union that has one). |
| 6 | `generator_tests/buffers.rs` `a_view_that_a_method_keeps_is_alive_across_collections_and_is_the_same_object`, and under `gc-stress`. |

## Unions

`ArrayBufferViewOrArrayBuffer` and its likes are the shared text (`CGUnionConversionStruct`): `TryConvertToArrayBufferView` then `TryConvertToArrayBuffer`, each `HeapX::from(object).map(RootedTraceableBox::new)`. A `DataView` is a view, a `Uint8Array` is a view, and an `ArrayBuffer` is a buffer; a `SharedArrayBuffer` is neither, so it is the string of a union that has one (`(ArrayBufferView or ArrayBuffer or DOMString)`, new in `TestUnionRules.webidl`) and an error of one that has not. The tests are `generator_tests/unions.rs` (the conversion by member, a detached buffer, and the union that holds a buffer across collections) and `generator_tests/buffers.rs` (`describe`).

## Where the stand-in differs from `mozjs`

| What | `mozjs` | The stand-in |
| --- | --- | --- |
| A `TypedArray` after its buffer was detached | Keeps the pointer and length of the first look (`to_vec` still gives bytes) | Finds them at each call (rule 2) |
| A view over a `SharedArrayBuffer` | Reading its bytes asserts that it is not shared | `from` gives `Err`, so the argument is a `TypeError` (rule 5) |
| `len()` of an `ArrayBufferView` | Bytes | Bytes (the same: the length of a `Float64Array` of 3 is 24) |
| A buffer over memory that Boa does not own (`NewExternalArrayBuffer`) | Works | Works (topic `foreign-buffers` of the fork, milestone 6a). The memory must be aligned to 8 bytes |

## What the standard asks that neither engine does here

A type that is not `[AllowResizable]` must refuse a resizable buffer (WebIDL, "convert … to an ArrayBuffer"). `mozjs` does not, and the generated text of SpiderMonkey's build does not, so neither does the Boa text; the tests above accept a resizable buffer as an argument and read it at its size at the call (rule 4). The change belongs to the generator for both engines and would change SpiderMonkey's output, which this issue must leave as it is. It is written here so that it is not lost.

## Tests, in one place

- `preck/js-check/tests/buffer_names.rs`: the names, on both engines.
- `preck/js-check/src/lib.rs` (`borrow_rules`): the programs that must and must not compile.
- `components/script_bindings/tests/generator_tests/buffers.rs`: the generated text, by hand, on Boa and under `gc-stress`; `unions.rs`: the union rule.
- `components/script_bindings/codegen/tests/test_boa.py`: no stub, note or marker names issue 19; the entry points of `TestBuffers` are written; the union has its conversions.
- The goldens of `TestBuffers`, `TestUnionRules` and `GenericUnionTypes`, on both engines.
