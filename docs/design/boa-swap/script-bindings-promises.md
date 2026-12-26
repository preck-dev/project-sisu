<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Promises on Boa

Issue 18 of [milestone 3](milestone-3.md) (step d). It extends what [issue 9](script-bindings-members.md) writes for each member and what [issue 12](script-bindings-errors.md) does with an error. This page says what the Boa back end writes for a member that returns or takes a promise, what the library and the stand-in add for it, and how the test build runs the jobs of a promise.

## What is written

| Construct | SpiderMonkey's glue | Boa's |
| --- | --- | --- |
| An operation that returns a promise | `CGMethodPromiseWrapper`: `name_promise_wrapper` calls the entry point and, if it fails, `exception_to_promise`; the member's `JSJitInfo` points at the wrapper, and `generic_method::<D, Policy, true>` turns a wrong `this` into a rejection too | The entry point of issue 9, through `generic_promise_method` (`boa/utils.rs`) in place of `generic_method`: a wrong `this`, an argument that cannot be read, and anything that the body leaves pending (too few arguments, a conversion that fails, an error of a `[Throws]` method) give a promise rejected with it, which is what the call returns. WebIDL: such an operation rejects and does not throw |
| A getter of a promise | `CGGetterPromiseWrapper`, the same for a getter | `generic_promise_getter` |
| The result | `(result).to_jsval(cx, rval)` of `<D::Promise as PromiseHelpers<D>>::StackRoot` | The same text: the embedder's promise converts itself |
| A `Promise<T>` argument | `FromJSValConvertible` of `<D::Promise as PromiseHelpers<D>>::StackRoot`, which `script`'s `Promise` implements with `Promise.resolve` of the value (`CallOriginalPromiseResolve`) | The same text. The test build's promise does the same |

`exception_to_promise` has a Boa version in `boa/utils.rs`, with a handle of `js::rust` in place of the raw handle that SpiderMonkey's generated wrapper passes; the body is the same (`JS_GetPendingException`, `JS_ClearPendingException`, `CallOriginalPromiseReject`, and the exception put back if no promise can be made). A panic is not turned into a rejection on either engine. `generic_static_promise_method` (a static operation that returns a promise) reads the `JSJitInfo` and stays SpiderMonkey's: static members are issue 13's, whose entry points can use the same `exception_to_promise`; its marker now names issue 13.

A dictionary member of a promise type converts with the shared `CGDictionary` text, so the one dictionary that waited for issue 18 (`TestDictionary` of `TestBinding.webidl`) waits now only for what its other members wait for.

## Names added to the stand-in and the library

- **Stand-in** (`preck/js`), at their `mozjs` paths and tested on both engines in `preck-js-check` (`tests/promise_names.rs`): `CallOriginalPromiseResolve`, `CallOriginalPromiseReject`, `NewPromiseObject`, `ResolvePromise`, `RejectPromise`, `GetPromiseState` and `js::jsapi::PromiseState`. `ResolvePromise` and `RejectPromise` settle any promise, whoever made it, as on SpiderMonkey: Boa 0.22.0 resolves a promise only through the resolving functions made with it, and our fork (topic `host-settle`) lets the host do what those functions do. Until [#1923](https://github.com/preck-dev/project-sisu/issues/1923) only the promises that `NewPromiseObject` made were settled. No interface that pages use could meet that: of the interfaces that take a page's promise (`ClipboardItem`, the callbacks of the streams), none settles it, they only wait for it. Only `TestBinding`, which the tests switch on, settles one.
- **`js::jobs`** (not a name of `mozjs`): the job executor and the rejection hook of the trial (`preck/dom-trial`, issue #148), moved to the stand-in. Every `Runtime` builds its context with them, and the trial uses them as before. `run_jobs` is the microtask checkpoint, `take_rejections` what the hook was told, and `unhandled` the rejections that no handler took. `script` gives SpiderMonkey a job queue and a rejection callback of its own; doing the same on Boa is milestone 4's.
- **Library** (`components/script_bindings`): `js.rs` has safe wrappers of these names, so that `boa/utils.rs` and the test files call none of the engine's API themselves (`etc/ci/check_engine_calls.py`; the lists do not change). `import.rs` gives the generated text the two new accessors.

## Tests

`tests/generator_tests/promises.rs`, in issue 7's build, on a thread of its own that fails if a DOM object is alive at its end, with and without `gc-stress`. `TestPromises` of the set (with a `[Throws]` operation now), in the text that the back end writes (the golden of `TestPromisesBinding.rs`), and a promise type of the test build in the place of `D::Promise`: a promise object made with `NewPromiseObject` and held by a `Heap`, which converts an argument with `CallOriginalPromiseResolve`. The jobs run when the test runs them, through `js::jobs`:

- a method that returns a promise that is settled later from Rust: its reaction runs at the next checkpoint and not before, and a promise rejected after a handler was added does not reach the hook;
- a method that rejects the promise it returns: with a handler, the hook is told of the rejection and of the handler, so nothing is unhandled; without one, the rejection is unhandled;
- an error of the method (`RangeError`, a `DOMException`), too few arguments, and arguments that do not convert: each is a rejected promise and not an exception, and the page goes on;
- a wrong `this` for each operation and for the getter: a promise rejected with a `TypeError`;
- a `Promise<T>` argument: a promise of the realm's `Promise` is itself, another value a new promise fulfilled with it, a thenable is followed, and a promise of a subclass is wrapped.
