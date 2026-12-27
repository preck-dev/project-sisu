<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Callbacks on Boa (issue 17 of milestone 3)

Callback functions and callback interfaces, step c of the plan: 43 callback functions and 3 callback interfaces
(`XPathNSResolver`, `NodeFilter`, `EventListener`), used 746 and 17 times. The text of `callback.rs` and of the
classes of the generator that write a callback (`CGCallbackFunction`, `CGCallbackFunctionImpl`, `CGCallbackInterface`,
`CallbackMember`) is **shared** with SpiderMonkey, as decision D3 of [milestone-3.md](milestone-3.md) says. What is
Boa's is the names under it, and one test that decides whether the fork has to change.

## What a callback is

A callback is a `RootedCallback<T>` (an `Rc` of the value and a `PermanentRoot` that keeps the function alive) or a
`TracedCallback<T>` (an `Rc` that only a traced place may hold: a dictionary, a field of a DOM object). The value is a
`CallbackObject<D>` with the function in a `Heap<*mut JSObject>` and the incumbent global. On Boa:

- the `Heap` is Boa's own (`preck/js/src/boa/gc.rs`) and is traced by the collector as any other;
- `RootedCallback<T>` and `TracedCallback<T>` have hand-written `JSTraceable` (`js::custom_trace!`), because `Rc<T>` has
  no `Trace`: SpiderMonkey reaches the callback through `Deref`, which Boa's `mark` cannot do. A `TracedCallback` holds
  no `PermanentRoot`; that is the whole difference between the two, as on SpiderMonkey;
- `from_parts` on both (hidden from the documentation) is what `create_callback_rooted` and `to_traced` do that does not
  name `D`, so that the test build, which has no `DomTypes` before issue 21, makes callbacks too.

## The call

The generated call is SpiderMonkey's text (`Call_`, `Call__` and the private `Call`), with `Call(cx, this, callable,
&HandleValueArray {…}, rval)`. `call_setup` of `callback.rs` is unchanged except that its engine half is a function of
its own, `in_callback_realm`, that needs no `D`:

1. enter the realm of the callback (`EnterRealm`);
2. run the call;
3. leave the realm (`LeaveRealm`);
4. if `ExceptionHandling::Report`, report the pending exception in the realm of the callback's global
   (`enter_auto_realm::<D>` and `report_pending_exception`, which stay in `call_setup`).

`run_a_script` and `run_a_callback` (the settings stack, `settings_stack.rs`) are ported by removing the `cfg`s: the
only thing they used that Boa did not have was `HideScriptedCaller` and `UnhideScriptedCaller`.

## The names (`preck/js/src/boa/callbacks.rs`)

| name | `mozjs` path | on Boa |
| --- | --- | --- |
| `IsCallable` | `jsapi` | `JsObject::is_callable` |
| `Call` | `rust::wrappers2` | `JsObject::call` with the values of the handles; a throw is the pending exception, and the result is false |
| `HandleValueArray` | `jsapi` | the same two fields, `length_` and `elements_` |
| `EnterRealm`, `LeaveRealm` | `rust::wrappers2` | `Context::enter_realm`, which gives back the realm that was left (boxed, as `*mut Realm`) |
| `JS_WrapObject` | `rust::wrappers2` | nothing: Boa has no compartments, an object is the same object in every realm |
| `HideScriptedCaller`, `UnhideScriptedCaller` | `jsapi` | nothing: Boa keeps no scripted caller |

`preck/js-check/tests/callback_names.rs` runs the same checks on both engines (what `IsCallable` says of a function, a
class, a bound function and an object; `Call` with a `this`, with arguments, with none, a throw, a value that is not
callable; entering a second realm and leaving it in the order of a stack; `JS_WrapObject` of an object and of null).

`rooted!(&in(cx) let mut argv = vec![])` is a rooted `Vec<JSVal>` on Boa now (`gc.rs`): `extend`, `set_index`,
`handle_at`, `handle_mut_at`, and the elements are kept by the collector while the vector is. It is what the generated
call puts its arguments in.

The vector's items are kept as long as the vector is, and the test `an_argument_that_only_the_call_holds_survives_a_collection_before_the_call`
(`generator_tests/callbacks.rs`, on Boa and under `gc-stress`) is what fails if they are not: the callback interface
`TestListener` has `describe(sequence<DOMString> items)`, so the argument is a new array that only `argv` holds, written
by `handle_mut_at` as the last write, and the operation is a getter that collects three times before the call reads it.
It fails when the vector keeps nothing and when a write through a handle does not keep its item.

## What the generator changed

- **No stub is left for a callback.** The conversions of callback functions and callback interfaces (arguments,
  dictionary members, unions, return values) are the shared text. `type_issue` no longer returns 17 for them, and the
  names `Call`, `IsCallable`, `HandleValueArray`, `call_setup`, `create_callback_rooted`, `wrap_call_this_value` and
  `JS_GetProperty` are off the list of names that are missing (`boa_missing_names.txt`).
- **An interface with several operations was never written.** `CallbackOperationBase` passed `needThisHandling` as
  `singleOperation`, and for a callback interface with more than one operation `CallbackMember.getImpl` wrote what is
  left of Gecko's `CallSetup s(CallbackPreserveColor(), aRv, …)`, which is C++. No interface of the real set has two
  operations, so nobody saw it. Every operation is now written as `Name_` and `Name__`, through `call_setup`, with
  the callback itself as `this`. One line of `codegen.py`; SpiderMonkey's output for the real set does not change.
- **A dictionary member of a callback interface type** had two faults, and no dictionary of the real set has one: it was
  not traced (`getTracingConversion` asked `isCallback()`, which a callback interface is not), and its `new` was called
  outside an `unsafe` block, in a function that is not `unsafe`. Both are fixed in `codegen.py`. `TracedCallback<T>`
  converts to a value, as `RootedCallback<T>` did.
- **A callback interface as an argument** on Boa: `…::new(cx, args.get(i).get().to_object())` is `unsafe`, and Boa's
  entry points are not `unsafe fn`s as SpiderMonkey's are, so the text is put in a block (`boa.py`,
  `BoaPerSignatureCall.guard_callback_interfaces`). A callback interface that is not nullable is checked to be an
  object first, as a callback function is.

## What the tests are

`tests/generator_tests/callbacks.rs` of `script_bindings` (Boa, and under `gc-stress`): the interface `TestCallbacks`
and its five callbacks, written by hand in the text that the generator writes for them (the goldens
`TestCallbacksBinding.rs`, `TestObserverBinding.rs`, `TestListenerBinding.rs`).

| test | what it asks |
| --- | --- |
| a callback function is called with its argument and no `this` | strict `this`, `arguments.length`, an arrow function, a bound function; not an object, not callable, no argument |
| optional and variadic arguments, a result | the trailing optional argument is left out (`argc`), one in the middle is `undefined`, the rest follow; the result is converted |
| a callback interface with one operation | an object (the operation is called on it by name, `this` is the object) and a function (it is the operation, `this` is undefined); a callable object is called itself |
| a callback interface with several operations | each is read by name when it is called; a function is not enough; a missing one is a `TypeError` that names it |
| an exception | rethrown (the same object) or reported (once, with the exception, in the realm of the callback's global); nothing is pending afterwards |
| `[LegacyTreatNonObjectAsNull]` | an object that cannot be called, and a value that is not an object, are null: no call and no error; an attribute that is not so declared throws |
| a callback in a field | the field alone keeps the function across collections; replacing it drops the old one |
| freed with its owner | the owner's `TracedCallback` is dropped when the owner is collected |
| the function's realm | see below |

The hand copy differs from the generated text in two places: `D` is not written (see the module's text), and
`call_setup` is `in_callback_realm` with a report that writes the exception down. The settings stack is not entered
(`run_a_script` asks for the `DomHelpers` of a `D`).

## `function-realm`: a callback is entered and reported in the function's realm

The test that decides the topic (milestone-3.md, section 5): a function that script made in a second realm (world 1)
is called as a callback from the first (world 0), and throws. Two things are asked: **in which realm the call runs**
(what `EnterRealm` entered) and **to which world's global the exception is reported**.

Boa 0.22 keeps `JsObject::get_function_realm` to itself, so the answer was world 0 for both, the caller's, and
`call_setup` reported to the wrong global. The fork's topic `function-realm` (issue #616) makes it public, and
`realm_of` (`preck/js/src/boa/object.rs`) asks it for every object that can be called (except the objects made by
`JS_NewObject` and the wrappers, which record their realm). The answer is now world 1 for both, as the standard says
(`a_callback_made_in_a_second_realm_is_called_in_that_realm_and_reported_to_its_global`). Bound functions and proxies
are followed. For a revoked proxy, which `get_function_realm` refuses, and for an object that is no function, the
realm is the one whose global object or `Object.prototype` is in the object's chain of prototypes (issue #1582):
Boa leaves a proxy the `Object.prototype` of the realm that made it in that slot
(`the_realm_of_an_object_is_the_one_that_made_it` in `preck/js/tests/evaluate_script.rs`). An object whose
prototype script set to another realm's is taken for that realm's.
