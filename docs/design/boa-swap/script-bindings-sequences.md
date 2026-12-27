<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Sequences, records, `any`, `object` and unions on Boa

Issue 15 of [milestone 3](milestone-3.md) (the rest of step b). It extends what [issue 9](script-bindings-members.md) writes for each member and what issue 14 writes for a dictionary. This page says what the Boa back end writes for these types, what the stand-in and the library add for it, where the stand-in differs from `mozjs`, and what the tests cover.

## What is written

The conversions of these types are the shared text: the Boa back end writes what SpiderMonkey's writes, and the library's types do the work on both engines.

| Type | Generated text | Who converts |
| --- | --- | --- |
| `sequence<T>` argument | `let arg0: Vec<T> = match FromJSValConvertible::from_jsval(cx, args.get(0), …)` | `js::conversions`: the value's `Symbol.iterator` method, then `next` until `done` (`js::rust::for_of`) |
| `sequence<T>` result | `(result).to_jsval(cx, rval)` of a `Vec<T>` | `js::conversions`: a new array of the realm, each item defined on it |
| `record<K, V>` | `Record<K, V>` | `script_bindings::record`, unchanged: the own keys of the object in the order of the standard (`GetPropertyKeys`), the enumerable ones (`JS_GetOwnPropertyDescriptorById`), each value read with `JS_GetPropertyById`; written with `JS_DefineUCProperty2` on a new plain object |
| `any` argument | `let arg0: HandleValue = args.get(0);` | Nothing: the handle of the argument |
| `object` or `any` result | `rooted!(&in(cx) let mut retval: …); this.Method(…, retval.handle_mut()); (retval).to_jsval(cx, rval);` | The method fills a rooted slot |
| `sequence<any>` or `sequence<object>` argument | `auto_root!(&in(cx) let arg0 = arg0);` after the conversion; the method takes a `CustomAutoRooterGuard<Vec<JSVal>>` | `js::gc::CustomAutoRooter` |
| `sequence<any>` result | `rooted_vec!(let mut retval);` | `RootedVec`, as milestone 2's issue 6 left it |
| A variadic argument of an interface type (`Node... nodes`) | `rooted_vec!(let mut arg0);`, then for each argument `arg0.push(Dom::from_ref(unsafe { &*slot }))` and at the call `&arg0.as_ref_slice()` | `RootedVec` of handles; `native_from_handlevalue` (a Boa version, by prototype id); `js::dom::DomSlice` |
| `sequence<Interface>` argument | `let arg0: Vec<DomRoot<D::Node>> = …` | `js::conversions` and the `DomRoot` conversion of `js::dom` |
| A member of a dictionary or of a union of type `any` or `object` | `RootedTraceableBox<Heap<…>>` | `RootedTraceableBox`, as milestone 2's issue 6 left it |
| A union | `CGUnionConversionStruct`'s text: `from_jsval` and one `TryConvertTo…` for each member | The members' own conversions |

`BoaPerSignatureCall.wrap_return_value` wrote `(result).to_jsval(…)` for every member. A member that returns `any` or `object` fills an out-parameter and returns `()`, so that text converted `()`. It now takes `CGPerSignatureCall`'s own choice between `result` and `retval`.

Three more places differ from SpiderMonkey's text, and each was found by compiling what issue 15 made the back end write:

- **A keyword as the name of an operation.** `IDBCursor.continue(optional any key)` is written now, and `fn continue` does not parse. The entry point is named as `CGAbstractMethod` names SpiderMonkey's (`continue_`); the property is still `continue`. A test reads every entry point of the 589 files for a keyword.
- **A row of DOM objects.** A variadic argument of an interface type is a rooted vector of handles that the method takes as `&[&T]`. SpiderMonkey reinterprets the row; Boa's `as_ref_slice` returns the references in a vector of their own, so the call borrows it (`&arg0.as_ref_slice()`).
- **A pointer read in a safe function.** The same argument reads the `*const T` that `native_from_handlevalue` gave. SpiderMonkey's entry point is an `unsafe fn`; Boa's is not, so the read is in an `unsafe` block. The pointer is good while the wrapper is alive, and the arguments hold the wrapper.

Among the 589 files only `TestBinding.passVariadicInterface` has such an argument, and that file is compiled only with the `testbinding` feature, so the build did not see it. The test set has one now (`TestSequences.adopt`).

### What still waits

A sequence, a record or a union waits for what its members wait for (`type_issue`): a sequence of callbacks for issue 17. The stub of a union names the issue that brings the name it lacks (`UNION_NAME_ISSUES` in `codegen/boa.py`): `IsCallable` for issue 17, `windowproxy_from_handlevalue` for issue 22. Since issue 19 the buffer sources are written ([`script-bindings-buffer-sources.md`](script-bindings-buffer-sources.md)). No stub, note or marker names issue 15, and a test fails if one does.

An attribute that is kept in a slot of its object (`[Cached]`, `[StoreInSlot]`) is written as an ordinary attribute since issue 13 ([`small-members.md`](small-members.md)): the getter of Boa does not read a slot (only an observable array has one), so each read calls the Rust method. None of the 589 files has such an attribute (two in `Notification.webidl` are commented out); the test set has one (`TestSequences.names`). The day a real one is added and returns an object, it needs the slot, or `a.x === a.x` is false.

## The order of a union

`CGUnionConversionStruct` writes the standard's algorithm (<https://webidl.spec.whatwg.org/#js-union>), and each rule that the test set holds has a test:

| Rule | Union of the test set |
| --- | --- |
| `null` and `undefined` are the null of a nullable union | `(boolean or double)?` |
| An object that is an interface of the union is that interface, by its prototype id | `(Node or DOMString)`, `(DOMString or Node)` |
| An object that is iterable is the sequence | `(sequence<long> or DOMString)` |
| An object is the sequence if it is iterable, the record if not | `(sequence<DOMString> or record<DOMString, DOMString>)` |
| An object, `null` and `undefined` are the dictionary | `(TestUnionOptions or long)` |
| An object is the record | `(record<DOMString, long> or DOMString)` |
| An object is itself | `(object or DOMString)` |
| A boolean is the boolean, a number is the number, the rest is the string | `(boolean or DOMString or double)` |
| With no string, the rest converts to the number | `(long or boolean)` |
| With no string and no number, the rest converts to the boolean | `(sequence<long> or boolean)` |

Two rules have no test yet, because their members wait for another issue: a callback function (17) and a buffer source (19). Each of those issues adds its own.

## Names added to the stand-in and the library

**Stand-in** (`preck/js`), at their `mozjs` paths, tested on both engines in `preck-js-check` (`tests/sequence_names.rs`):

| Path | Names |
| --- | --- |
| `js::conversions` | `Vec<T>` and `[T]` to a value, `Vec<T>` from a value; `*mut JSObject` from a value; `NonNull<JSObject>`, `Heap<*mut JSObject>`, `Box<T>`, `Rc<T>` and `HandleValue` to a value; `Box<Heap<T>>` from a value |
| `js::rust` | `for_of` and `ForOfIterationFailure`; `IdVector`; `HandleId`, `MutableHandleId`; `CustomAutoRooterGuard`; `HandleValue::null()` and `HandleValue::undefined()` |
| `js::gc` | `CustomAutoRooter`, `CustomAutoRooterGuard`, `CustomTrace` |
| `js` | the macro `auto_root!` |
| `js::jsapi` | `jsid`, `Symbol` (opaque), `PropertyDescriptor`, `MutableHandleIdVector`, `JSITER_OWNONLY`, `JSITER_HIDDEN`, `JSITER_SYMBOLS`, `JSPROP_ENUMERATE`, `JSPROP_READONLY`, `JSPROP_PERMANENT` |
| `js::rust::wrappers2` | `GetPropertyKeys`, `JS_GetOwnPropertyDescriptorById`, `JS_GetPropertyById`, `JS_IdToValue`, `JS_DefineUCProperty2`, `IsArrayObject`, `JS_FreezeObject` |

How they are built:

- **`for_of`** uses Boa's public API only: it reads `Symbol.iterator` of the value, calls it, reads `next` once, and for each step calls `next` and reads `done` and then `value` of the result. Boa's own `IteratorRecord::step_value` is not public. No change to Boa is needed.
- **`jsid`** is 64 bits with SpiderMonkey's tags: an `int32` index, a pointer to a string, a pointer to a symbol, or nothing. It is `Copy` and keeps nothing alive. A rooting slot (`rooted!`) or an `IdVector` holds the counted handle of the string or the symbol. An index above `i32::MAX` is a string key, as on SpiderMonkey. A symbol is a pointer through the fork's topic `raw-handles` (`symbol_as_raw`, `symbol_ref_from_raw`), which the stand-in already uses for objects and strings.
- **`IdVector`** is a `Vec` of keys with a counted handle for each, outside Boa's heap, so it is a root by being there.
- **`GetPropertyKeys`** lists own keys only (`JSITER_OWNONLY` must be set; nothing in the library asks for more). Whether a key is enumerable is asked through Boa's own `Object.getOwnPropertyDescriptor` function, called from Rust and not looked up on the global, so script cannot change it. A proxy's traps run in the order of the standard.
- **`CustomAutoRooter`** takes a counted handle for each thing that its value points at when it is made, and holds them until it is dropped.

**Library** (`components/script_bindings`):

- `record.rs` is the same file on both engines: its `cfg` gates are gone. The one change is that the result of `JS_IdToValue` is checked (see below).
- `conversions.rs`: `is_array_like` has a Boa version, which asks the prototype id of a wrapper where SpiderMonkey's reads the class of the object, and so has `native_from_handlevalue`.
- `import.rs` gives the generated text `CustomAutoRooterGuard` from `js::rust`, `is_array_like`, `native_from_handlevalue` and `DomSlice`.
- `js.rs`: the safe wrappers of the names above are compiled on both engines.

## Where the stand-in differs from `mozjs`

| | SpiderMonkey | Stand-in on Boa |
| --- | --- | --- |
| A `Symbol.iterator` property that is `null` | `for_of` throws a `TypeError` | The value is not iterable, as the standard's `GetMethod` has it, so a union goes on to its next member |
| A rooted `Vec` of bare pointers that is changed after it was rooted | The collector reads the vector at each collection, so a pointer pushed later is rooted | The handles are those of the vector as it was given, so `CustomAutoRooterGuard` has `Deref` and no `DerefMut` |
| `IsArrayObject` of a proxy whose target is an array | True | False: Boa does not offer the standard's `IsArray` to an embedder. `is_array_like` is used to choose between overloads, where a proxy of an array is then taken for the other overload |
| The items of a sequence while it is read | Each converted item is unrooted until the caller roots the `Vec` | Every value that the iterator gave is also kept until the last one is converted, so a `sequence<any>` or a `sequence<object>` is safe when converting a later item runs script. A string among them is then put on the thread's list of young strings again, which keeps it until the caller has rooted the `Vec` |

The last row is not a difference in what script sees. `mozjs` relies on its collector not running between the conversion and the caller's `auto_root!`; under `gc-stress` Boa collects at every allocation, and the tests of fresh objects and of fresh strings from a generator fail without it. The strings need the second step because a string of Boa is counted and not collected: the pointer in a `JSVal` is kept good by a list that the thread empties when it makes the first string after a collection, and with a collection between two items the list held only the last one (the test program ended with SIGSEGV in the first run under `gc-stress`).

A sequence inside a sequence is as in `mozjs`: what the inner iterator gave is kept while the inner sequence is read, and no longer. None of the 589 files has a sequence of sequences of `any` or of `object`.

## Tests

`tests/generator_tests/sequences.rs` and `unions.rs`, in issue 7's build, each test on a thread of its own that fails if a DOM object is alive at its end, with and without `gc-stress`:

- **Sequences**: read from an array, a `Set`, a generator and a hand-written iterator; the order of `next`, `done`, `value` and the conversion of each item; a value that is not iterable; what the iterator or an item throws; written as a new array whose items are defined on it.
- **Records**: the order of the keys, enumerable own properties only, getters, the order in which a proxy's traps run, an index above `2^31`, a symbol key, what a getter or a trap throws; written with a data property for each key, `__proto__` included.
- **`any` and `object`**: an `any` argument as a handle, an `object?` result through a rooted slot, an optional `any` and an `any` result (on an operation named `continue`), a `sequence<any>` rooted for the call and given back through a rooted vector, a `sequence<object>` kept by the DOM object in a field that the collector traces, with a cycle through the object's own wrapper. The test methods run a collection before they read their arguments, so the rooter of the glue is what holds a value that script let go of.
- **Rows of DOM objects**: a variadic `Node` argument and a `sequence<Node>`, with an `Element` taken as a `Node` and an `EventTarget` refused.
- **Unions**: each rule of the table above, by converting a value that script made with the generated union type and reading the member in Rust; each member written back; the two unions with an interface, through `TestUnions` in the text that the back end writes.

The generated unions with no interface among their members are compiled by the crate and used as they are. A union with an interface is generic over `DomTypes`, which the test build does not implement on Boa until issue 21, so those two are written by hand in the generated text, as the interfaces are.
