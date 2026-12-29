<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# The first slice of the stand-in on Boa

- **Issue:** [#39](https://github.com/Preckster/project-sisu/issues/39), issue 6 of milestone 1 in [the plan](../boa-swap.md#6-the-first-milestone-as-issues)
- **Code:** `preck/js/src/boa/` (the stand-in) and `preck/js-check/` (the test suite)

The plan's central claim (section 3) is that code written against SpiderMonkey's names can mean the same thing on Boa. This slice tests it with the smallest set of names that the plan's measurements say most of Servo's files use, and with one test suite that is built twice from the same source, once with each engine.

## What is offered

With the feature `boa` on and `spidermonkey` off, `preck-js` offers these names at the paths where `mozjs` 0.28 has them. A file that uses only these names compiles against either engine.

| Path | Names |
| --- | --- |
| `js::context` | `JSContext`, `NoGC` |
| `js::realm` | `CurrentRealm`, `AutoRealm` |
| `js::jsapi` | `JSObject`, `Heap` |
| `js::rust` | `HandleObject`, `HandleValue`, `MutableHandleObject`, `MutableHandleValue` (and `Handle`, `MutableHandle`) |
| `js::jsval` | `JSVal` with `UndefinedValue`, `NullValue`, `ObjectValue` (and the other constructors) |
| `js` | the macro `rooted!` |
| `js::conversions` | `ToJSValConvertible` and `FromJSValConvertible` for booleans, numbers and strings (and `Option` of them) |

The issue's list is not enough to run a test, so the test crate also needs these names, at the same paths as in `mozjs`. They are listed here so that nothing is hidden:

| Path | Names | Why the test needs them |
| --- | --- | --- |
| `js::rust` | `JSEngine`, `Runtime`, `RealmOptions`, `SIMPLE_GLOBAL_CLASS`, `Trace` | to start an engine, a runtime and a global object |
| `js::rust::wrappers2` | `JS_NewGlobalObject`, `JS_NewPlainObject`, `JS_NewObject`, `JS_GetProperty`, `JS_SetProperty`, `JS_GC`, `JS_IsExceptionPending`, `JS_ClearPendingException` | to make objects and read and write properties, to collect, and to see an exception |
| `js::jsapi` | `GCReason`, `OnNewGlobalHookOption`, `JSTracer`, `JSClass`, `JSClassOps`, `GCContext`, `JSCLASS_FOREGROUND_FINALIZE` | arguments of those functions, and an object that counts how many of its kind have been freed |
| `js::gc` | `Rootable`, `RootedGuard`, `GCMethods`, `RootKind` | a struct that `rooted!` may hold |
| `js::conversions` | `ConversionResult`, `ConversionBehavior` | the result and the setting of the conversions |
| `js::error` | `throw_type_error` | used by the conversions |

Since #138 the stand-in also offers the rooting containers and the raw value roots that the memory files of `script_bindings` import:

| Path | Names |
| --- | --- |
| `js::gc` | `RootedTraceableBox`, `RootedVec`, `RootableVec` |
| `js` | the macro `rooted_vec!` |
| `js::rust::wrappers2` | `AddRawValueRoot`, `RemoveRawValueRoot` (with `&JSContext`) |
| `js::jsapi` | `AddRawValueRoot`, `RemoveRawValueRoot` (with the raw context) |

Since #297 (issue 3 of [milestone 3](milestone-3.md), [decision record 0006](../../decisions/0006-a-jscontext-in-a-native-function.md)) a `JSContext` is a pointer to Boa's `Context` alone: `js::jsapi::JSContext` (`js::context::RawJSContext`) is `#[repr(transparent)]` over it, and the pending exception is in the context's host data. These names are added:

| Path | Names |
| --- | --- |
| `js::rust` | `Runtime::get` |
| `js::rust` | `evaluate_script` and `CompileOptionsWrapper`, which the harness of the test build of `script_bindings` runs script with (#301) |
| `js::context` | `in_native_function` (not a name of `mozjs`: the step from a native function of Boa to a `JSContext`), and `native_functions_running` for tests |

Since issue 12 of [milestone 3](milestone-3.md) (errors, overloads, optional arguments and enums, [the page](script-bindings-errors.md)), for the error path of the generated glue, tested on both engines in `preck-js-check` (`tests/exception_names.rs`):

| Path | Names |
| --- | --- |
| `js::error` | `throw_range_error` |
| `js::jsapi` | `ExceptionStackBehavior` (both values do the same on Boa: it keeps no stack with an exception) |
| `js::rust::wrappers2` | `JS_SetPendingException`, `JS_GetPendingException` (an error that the engine made, a `TypeError` of a conversion say, is made an object when it is read, and that object stays pending, so two reads give the same object) |

Since issue 18 of [milestone 3](milestone-3.md) (promises), for the members that return or take a promise and for the tests of the generated glue, tested on both engines in `preck-js-check` (`tests/promise_names.rs`):

| Path | Names |
| --- | --- |
| `js::jsapi` | `PromiseState` |
| `js::rust::wrappers2` | `CallOriginalPromiseResolve` (`Promise.resolve` with the realm's original `Promise`), `CallOriginalPromiseReject`, `NewPromiseObject`, `ResolvePromise`, `RejectPromise` and `GetPromiseState`. `ResolvePromise` and `RejectPromise` settle any promise, as on SpiderMonkey, through the topic `host-settle` of our fork. |
| `js::jobs` | Not a name of `mozjs`: the job executor (`Jobs`) and the rejection hook (`Hooks`) that every runtime's context is built with, moved here from the trial (`preck/dom-trial`, which uses them). `run_jobs` runs the queued jobs, as a microtask checkpoint does; `take_rejections` gives what the hook was told (a promise rejected with no handler, a handler added later), and `unhandled` the rejections that no handler took. SpiderMonkey's job queue and rejection callback are `script`'s, milestone 4's. |

Since issue 15 of [milestone 3](milestone-3.md) (sequences, records, `any`, `object` and unions, [the page](script-bindings-sequences.md), which also lists where these differ from `mozjs`), tested on both engines in `preck-js-check` (`tests/sequence_names.rs`):

| Path | Names |
| --- | --- |
| `js::conversions` | `Vec<T>` and `[T]` to a value, `Vec<T>` from a value (through `for_of`); `*mut JSObject` from a value; `NonNull<JSObject>`, `Heap<*mut JSObject>`, `Box<T>`, `Rc<T>` and `HandleValue` to a value; `Box<Heap<T>>` from a value |
| `js::rust` | `for_of` and `ForOfIterationFailure` (the iterator protocol, through Boa's public API); `IdVector` (a list of keys that roots them); `HandleId`, `MutableHandleId`; `CustomAutoRooterGuard`; `HandleValue::null()` and `HandleValue::undefined()` |
| `js::gc`, `js` | `CustomAutoRooter`, `CustomAutoRooterGuard`, `CustomTrace` and the macro `auto_root!`: a Rust value that holds bare pointers, rooted for a call. The handles are taken when the rooter is made, so the guard gives the value out for reading only |
| `js::jsapi` | `jsid` (64 bits with SpiderMonkey's tags: an `int32` index, a string, a symbol or nothing; an index above `i32::MAX` is a string key), `Symbol` (opaque), `PropertyDescriptor`, `MutableHandleIdVector`, `JSITER_OWNONLY`, `JSITER_HIDDEN`, `JSITER_SYMBOLS`, `JSPROP_ENUMERATE`, `JSPROP_READONLY`, `JSPROP_PERMANENT` |
| `js::rust::wrappers2` | `GetPropertyKeys` (own keys only, in the order of the standard), `JS_GetOwnPropertyDescriptorById`, `JS_GetPropertyById`, `JS_IdToValue`, `JS_DefineUCProperty2`, `IsArrayObject` (false for a proxy of an array), `JS_FreezeObject` |

## How it is built

Boa's collector needs no registration: a handle outside its heap is a root. So the rooting types of SpiderMonkey are the counted handles (plan, section 3):

- A `rooted!` variable and a `Heap` are slots that hold the value and, next to it, one counted handle to what the value points at. A `MutableHandle::set` replaces both.
- A `JSVal` is eight bytes and `Copy`, tagged in the bits of a `NaN`, as SpiderMonkey's is. It holds the address of an object or a string and keeps nothing alive. The tags are modelled on SpiderMonkey's; the tests check the size and what the values mean, not the bits.
- `*mut JSObject` is the address of the object itself: the allocation in Boa's collector that a `JsObject` is a counted handle to. Since #150 the stand-in gets it from the fork's topic `raw-handles` (decision record 0003, `boa_engine::value::raw_handles`); Boa 0.22 has no way to turn a `JsObject` into a raw pointer and back, and in the first slice the stand-in used boxes of its own and a table per thread (issue 18 removed them, see row 3). `*mut JSString` is the address of a string's allocation (`JsString::into_raw`); Boa's strings are counted, not collected, so the thread keeps every string it hands out until the first call after the next collection, which is what a pointer to a string of SpiderMonkey is worth.

## Where SpiderMonkey's behaviour is not matched exactly

Each row says what SpiderMonkey does and what the stand-in does. The first two rows were measured on both engines with a probe (a test that is not kept) and the others follow from the code.

| # | SpiderMonkey | Stand-in on Boa |
| --- | --- | --- |
| 1 | The collector moves objects: a pointer that was valid before a collection can change. Measured: it did, for a plain object that was rooted. | Objects do not move. Measured: the pointer was the same after a collection. Code must not rely on either; the shared tests compare pointers only between collections. |
| 2 | A double with an integer value stays a double when it is stored in a property and read back. Measured: `5.0` came back as a double. | Boa gives it back as an int32. Measured: `5.0` came back as an int32. `-0.0` and a number that is not an integer come back unchanged on both. Compare with `is_number` and `to_number`, as the tests do. |
| 3 | `*mut JSObject` is the object. | **Matched since #150.** It is the object's address, the same for every pointer to one object for as long as the object lives. (The first slice had a box that held the object, and a table that gave one box for one object while the box was alive; a later pointer to an object whose box a collection had freed was another address. Both are gone.) |
| 4 | `Traceable::trace` is called by the collector, with a tracer, for every rooted struct, and there are implementations for `JSVal`, `Rc`, `Cell`, `RefCell`, maps, arrays, tuples and more. | Boa's collector counts handles, and does not ask a struct to report anything through a tracer. Since #142 (issue 10 of milestone 2), `js::gc::Traceable` **is Boa's `Trace`** (decision D2): the stand-in's own trait, which had the signature of SpiderMonkey's and which the engine never called, is gone, so that a type has one trait to implement and can be put in a `Gc`. A type that has it also has Boa's `Finalize`, which `js::impl_finalize!` writes on Boa and leaves out on SpiderMonkey. `Heap`, `Rooted` and the handle they hold (`Keep`) report that one handle, so that a `Heap` inside an object of Boa's collector is not a root (`preck/js/tests/heap_in_the_collector.rs`); outside the collector (on the stack, in a `Box`) nothing traces it and it is a root. Boa implements `Trace` for the standard types (numbers, `String`, `Option`, `Vec`, `Box`, `Cell`, maps and more), so a struct of those compiles as a `Rootable` where it did not in the first slice; a struct that holds a bare `JSVal` or raw pointer still does not (no impl), which is a compile error and not a silent leak. `JSTracer` has nothing in it and nothing takes it. `js::glue::CallObjectTracer` is a no-op, `js::jsapi::TraceKind` and `GCTraceKindToAscii` exist for the names in `script_bindings/trace.rs`. A hand-written impl is written with `js::custom_trace!(this, mark, { mark(&this.a); })`, which is Boa's own macro on Boa (the three methods of `Trace`) and the one `trace` of SpiderMonkey's trait there; `#[derive(JSTraceable)]` and `#[dom_struct]` write theirs through it (`dom-structs.md`). |
| 5 | `Handle::from_marked_location` takes any location that the collector knows. | It must be the value of a stand-in slot (`rooted!`, `Heap`), because a `MutableHandle::set` finds the counted handle next to the value. `Heap::get_unsafe` gives a pointer through which a write skips the counted handle. |
| 6 | `MutableHandle::set` needs `T: Copy`. | It needs `T: Copy + RootKind`, which `*mut JSObject`, `*mut JSString` and `JSVal` are. |
| 7 | An object knows its realm. `AutoRealm::new` on any object enters its realm. | Boa cannot say which realm an object belongs to. Since #150 there is no box to record it in, so `AutoRealm::new` finds the realm in this order: a wrapper's own (its data records its world's realm), the realm that an object made by `JS_NewObject` was made in (its data records it), the realm of a function, which Boa says (`JsObject::get_function_realm`, public since the fork's topic `function-realm`, issue #616; it follows bound functions and proxies), and, for any other object and a revoked proxy of a function, that of the first one that is known in the object and its chain of prototypes: a global object that the thread made with `JS_NewGlobalObject` or started with, or the `Object.prototype` of its realm (a weak map with two entries for each realm, none for each object; issue #1582). The walk stops at a window proxy or a `Location`, whose stored slot need not be of its window's realm. Without either, the realm that is current. An object whose prototype script set to one of another realm is taken for that realm's. |
| 8 | A context outside every realm has no current realm, and `CurrentRealm::assert` panics there. | A Boa context always has a realm, so `CurrentRealm::assert` never panics. |
| 9 | `JS_NewGlobalObject` takes a class, principals, a hook option and options. | They are ignored. The global is Boa's global object, with all standard classes. `SIMPLE_GLOBAL_CLASS` is a class with no operations. |
| 10 | A class has the operations of `JSClassOps`, and a finalizer receives the dying object. | **Matched in part since #150.** Only `finalize` is used. It receives the dying object's address as its second argument (the first, the `GCContext`, is null). The address is good while the finalizer runs, and nothing of the stand-in may be called on it: Boa has no private slots to read, and a counted handle to an object that is being freed would bring it back. Boa's collector allows that (issue 1992 of the browser); the browser may not, because `finalize` frees the Rust struct. `boa_gc::control::brought_back()` counts the collections in which something came back, and a debug build asserts that it is 0 after `JS_GC`, at the end of a `Runtime` and in `shut_down_thread` (`preck/js/tests/dom_brought_back.rs`). The other operations exist as fields of type `Option<unsafe extern "C" fn()>` and are ignored: a function with SpiderMonkey's signature in one of them does not compile. |
| 11 | `JSVal` can hold symbols and big integers. | Not in this slice; **since issue #1582** it can, with SpiderMonkey's tags, and `JS_IdToValue` of a key that is a symbol gives the symbol. |
| 12 | `JS_GC(cx, reason)` collects the zones and compartments that the reason selects. | It runs Boa's collection of the whole thread's heap, whatever the reason. `GCReason` has one variant, `API`. |
| 13 | `JSEngine::init` can be called once per process; a `Runtime` can have child runtimes for threads. | The first is matched. Child runtimes are not offered. |
| 14 | The exceptions that a conversion leaves pending can be read and cleared. | They can be tested and cleared (`JS_IsExceptionPending`, `JS_ClearPendingException`). They cannot be read. |
| 15 | Conversions exist for sequences, records, objects, symbols, `Finite`, `Rc`, `Box`, typed arrays and more. | Booleans, numbers, strings, `Option` and `JSVal`; **since issue 15 of [milestone 3](milestone-3.md)**, sequences (`Vec<T>`, read through the iterator protocol and written as arrays), objects (`*mut JSObject`, `NonNull<JSObject>`, `Heap<*mut JSObject>`, `Box<Heap<T>>`), `Box` and `Rc`. Records are the library's (`script_bindings::record`). No symbols, no typed arrays (issue 19). The message of an `EnforceRange` failure is the same; the engine's own error messages are Boa's. |
| 16 | `evaluate_script`, functions, native calls, property descriptors, ids and the `JSString` functions exist. | **`evaluate_script` and `CompileOptionsWrapper` since #301** (issue 7 of [milestone 3](milestone-3.md): the harness of `script_bindings`' test build is written once, in SpiderMonkey's own names, and runs under both engines; `preck/js/tests/evaluate_script.rs`). `evaluate_script(cx, global, script, rval, options)` enters the realm of `global`, runs the script, and stores the value in `rval`; a script that throws leaves the error pending and gives `Err(())`. The options hold the name and the first line of the script, which Boa does not use (an error's stack has no file name). The rest is not in this slice. |
| 17 | `preck-js` with the feature `spidermonkey` offers `mozjs` whole. | With both features on, `spidermonkey` wins and the Boa side is not compiled, because the two sides use the same names and Cargo features add up. Boa is offered only with `--no-default-features --features boa`. |
| 18 | `RootedVec<T>` roots every `Traceable` item, raw values included: `RootedVec<JSVal>` and `RootedVec<*mut JSObject>` work, and `JS::HandleValueArray` can be made from the first. `rooted_vec!` and `RootableVec` register the vector with the collector. | The vector is a plain `Vec` outside Boa's heap, so it is a root by being there, and each item must hold its own counted handle (`Box<Heap<…>>`, later `Dom<T>`). `JSVal` and `*mut JSObject` are not `Traceable` here (row 4), so `RootedVec<JSVal>` and `RootedVec<*mut JSObject>` do not compile: an error, not a leak. The conversion to `HandleValueArray` is not offered. Nothing registers anything. Nothing in `components/` uses a `RootedVec` of raw values (a search of its type arguments finds only `Box<Heap<…>>`, `DomRoot`, `Dom` and structs). |
| 19 | `RootedTraceableBox<T>` registers the pointer with a table that the collector reads, so the contents are rooted whatever the box is a field of, and `into_box` ends the rooting. | The box is a `Box` outside Boa's heap, and its contents hold their own handles (row 4), so they are roots. As a field of an object in Boa's collector it implements Boa's `Trace` (when `T` does) and hands every call on to its contents, as a `Box` does, so there its contents are traced with the object and are not roots: a cycle through the box is freed on Boa (on SpiderMonkey it is rooted and leaks), and the handles are given back when the object is swept, because a handle that is dropped with a swept object is given back. (A first version that reported nothing to the collector leaked what the box held; found by `preck/js/tests/rooted_containers_in_the_collector.rs`.) After `into_box` the `Box` that is returned still holds its `Heap`s, so what they point at stays alive for as long as that `Box` does, where on SpiderMonkey it is unrooted. `T` must be `Traceable`, which a struct with a bare `JSVal` or `Rc` field is not (row 4). It is not `Send`, as on SpiderMonkey. |
| 20 | `AddRawValueRoot(cx, vp, name)` makes the location `vp` a root until `RemoveRawValueRoot(cx, vp)`; the value is read at each collection, so a later write is seen; the roots belong to the runtime. | The value in `*vp` is read once, by `AddRawValueRoot`, and a counted handle to it goes into a table of the thread. A write through a slot of the stand-in (`Heap::set`, `MutableHandle::set`, `RootedGuard::set`) at the same address updates the entry; a write through the bare pointer is not seen, and a value that was written that way is not kept. The location must hold a live value when it is added (on SpiderMonkey, a value that is garbage until the next collection is not a problem). `name` and `cx` are not used. It always returns true. A second `AddRawValueRoot` at the same address replaces the entry, and one `RemoveRawValueRoot` ends it, as on SpiderMonkey; removing a location that is not a root does nothing. The entry holds its handle whatever becomes of the memory at `vp`, so a root that is never removed keeps its value until the runtime ends, when the table is dropped. A root added on one thread is removed on that thread only. Both functions are offered where `mozjs` has them: `js::rust::wrappers2` (with `&JSContext`) and `js::jsapi` (with the raw context). |
| 21 | `Runtime::get()` gives the context of the thread, which `script_bindings/permanent_root.rs` uses when a `PermanentRoot` is dropped. | **Matched since #297.** It gives the pointer that the runtime's `JSContext` holds while the thread has a runtime, and `None` before and after (`preck/js/tests/native_context.rs`). One difference: `JSContext::from_ptr` on it panics while a native function that `js::context::in_native_function` runs is running on the thread, because that function's own `JSContext` is the one to use then ([decision record 0006](../../decisions/0006-a-jscontext-in-a-native-function.md)). |

What the fork of Boa changed: the topic `raw-handles` (decision record 0003) lets `*mut JSObject` be the object itself, which removed the boxes and the table (rows 3 and 10, since #150). It does not give an object's realm (row 7): that needs a topic of its own, and the stand-in finds the realm as row 7 says. It was not needed to answer the question of this slice.

## The tests

Each file of `preck/js-check/tests/` has one test, because SpiderMonkey's engine starts once per process, and uses only the names above.

| File | What it covers |
| --- | --- |
| `objects.rs` | Making an object. Reading and writing a property of each kind of value through handles, an object coming back as the same pointer, a write through the object that came back, all of it after a collection. |
| `heap.rs` | A `Heap` of an object and of a value inside a struct with a `Trace` implementation, rooted by `rooted!`. It survives two collections with garbage around it, keeps its property, and is freed after the struct is gone. |
| `rooted.rs` | A `rooted!` object and value survive two collections and are freed after their scope; five objects that nothing roots are freed by the first collection. |
| `conversions.rs` | Numbers (every integer width, with wrapping, `EnforceRange` and `Clamp`, `f32`, `f64`), booleans, strings (with a non-BMP character, an embedded NUL and the empty string) and `Option`, to a value and back, from values of other kinds, and through a property. |
| `realms.rs` | Making a second realm, entering it, writing to its global, entering a third inside it, and leaving both in order. |
| `rooted_traceable_box.rs` | (#138) A `RootedTraceableBox` holding a struct of `Heap`s survives collections with garbage around it, also after being moved into a vector and out again and through a function; a box of one `Heap` gives its handle; `into_box` gives the contents back; dropping a box frees what it held. |
| `rooted_vec.rs` | (#138) `rooted_vec!` in its three forms: the items survive two collections, an item taken out and dropped is freed, growing the vector past its capacity loses nothing, and the scope's end frees the rest. |
| `raw_value_root.rs` | (#138) `AddRawValueRoot` on a `Box<JSVal>` keeps the object alive through two collections after the `rooted!` slot that carried it is gone, and `RemoveRawValueRoot` (twice) gives it up; a root on the value of a `Heap` follows the next value that the `Heap` is given. |

`preck/js/tests/rooted_containers_in_the_collector.rs` (#138, Boa only, because it names Boa's own types) covers what the shared suite cannot: a `RootedTraceableBox` that is a field of an object in Boa's collector is traced like any field, so a cycle through it is freed, and the same box outside the collector is a root; a raw value root made on the `Heap` of such an object keeps the value after the object is freed, until it is removed; and a root that is never removed is dropped with the runtime, which then ends in order.

The objects that count their finalizations are what show that a collection frees what is not rooted and keeps what is. A test that passes whether or not the collector works would show nothing, so the suite was also run against four deliberately broken versions of the stand-in: finalizers never called; `JS_GC` doing nothing; a slot that does not keep its object alive; and no table, so that two pointers to one object differ. Each of them fails some of the tests, and the unbroken stand-in passes all of them.

## How to run it

```sh
cargo test -p preck-js-check --no-default-features --features spidermonkey      # SpiderMonkey
cargo test -p preck-js -p preck-js-check --no-default-features --features boa   # Boa
```

`preck-js-check` takes `preck-js` from the entry `preck-js` of the root `Cargo.toml`, which is the same crate as `js` there, without its default feature, so that the feature of the test crate decides the engine.
