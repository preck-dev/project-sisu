<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Indexed and named properties on Boa, and what a read costs

- **Status:** done with issue 20 of [milestone 3](milestone-3.md) (#314), and the observable arrays in [their own document](observable-arrays.md)
- **Date:** 16 December 2026; the object is no `Proxy` any more since 26 December 2026 ([#1998](https://github.com/preck-dev/project-sisu/issues/1998))
- **Builds on:** [the wrappers](dom-wrappers.md) (#141), [unforgeable members](unforgeable-members.md) (#310, issue 16), [errors and overloads](milestone-3.md) (#306, issue 12)

An interface with a `getter`, `setter` or `deleter` that has an unsigned long or a DOMString for its first argument gives its objects *indexed* or *named properties*: `list[0]`, `storage.key`, `delete storage.key`. WebIDL calls such an object a *legacy platform object* (<https://webidl.spec.whatwg.org/#legacy-platform-object>), and its internal methods are the standard's, not ordinary ones. SpiderMonkey makes each of them a proxy with a handler of its own. The 589 files have 36 such interfaces (`NodeList`, `HTMLCollection`, `HTMLOptionsCollection`, `DOMTokenList`, `Storage`, `DOMStringMap`, `CSSStyleProperties`, `Document` and its two descendants, and so on); with `Location`, which is cross-origin and waits for 6e, they are the 37 descriptors that the generator calls proxies.

## 1. What was written

| SpiderMonkey (`codegen.py`, `proxyhandler.rs`) | Boa |
| --- | --- |
| `CGDOMJSProxyHandler_get`, `_getOwnPropertyDescriptor`, `_hasOwn`, `_defineProperty`, `_delete`, `_ownPropertyKeys`, `_getOwnEnumerablePropertyKeys` and `_className`: a class of its own for each trap, and for each interface a `DOMProxyHandler` struct with `static` data | `BoaProxy` in `codegen/boa.py`, which writes for each interface the operations as functions (`proxy_indexed_getter`, `proxy_indexed_setter`, `proxy_named_getter`, `proxy_named_setter`, `proxy_named_deleter`, `proxy_length`, `proxy_supported_names`) and the table `BindingTables::<D>::PROXY` that holds them and the two extended attributes. The internal methods are the library's |
| the body of the getter, setter and deleter, written inline in each trap with SpiderMonkey's `jsid`, `RawMutableHandleValue` and `ObjectOpResult` | the same classes (`CGPerSignatureCall`, `CGProxyIndexedGetter` and so on) write the call and the conversions, and `generic_proxy_getter`, `generic_proxy_setter`, `generic_proxy_deleter`, `generic_proxy_length` and `generic_proxy_names` (`boa/proxyhandler.rs`) unwrap the target, make the `JSContext` and run the body under `wrap_panic` |
| `proxyhandler.rs`: `DOMProxyHandler`, `JSProxyHandlerOwnPropertyKeys`, `get_prototype_if_ordinary`, `ensure_expando_object` and the rest | `js::dom::proxy` (`preck/js/src/boa/dom/proxy.rs`): the algorithm of the standard once, over the table. The table of the traps and what is not matched is at the head of `boa/proxyhandler.rs` |
| `CreateInterfaceObjects`'s `RegisterProxyHandlers`: a handler for each interface, process-wide, `static` | `create_proxy_handler`, the last call of `CreateInterfaceObjects`: the world keeps the interface's table (`js::dom::set_world_proxy_handler`). `RegisterProxyHandlers` is an empty function that says so |
| `Wrap` makes an object of the proxy class with the handler | `js::dom::wrap` (`wrapper_in`) makes the ordinary wrapper first, with the unforgeable members of issue 16, and then, if the world has a table for the interface, an object with the internal methods of `js::dom::proxy` in front of it. That object is what `wrap` returns, what the reflector points at and what script sees |
| `UnwrapProxy`, `GetProxyReservedSlot`: the DOM object is in a reserved slot of the proxy | `js::dom::unwrap_dom` and `wrapper_world`, `wrapper_realm` see through the proxy to the wrapper that holds the DOM object (`js::dom::proxy::proxy_target`), with no trap and no context |
| the expando object, in a reserved slot, that holds what script puts on the proxy | none: **the proxy's target is the wrapper**, and what script sets is a property of it |
| `DOMProxyShadowsResult`, `DOMProxyShadows` | not needed (section 4) |

## 2. The design, and why

**The target is the ordinary wrapper.** Behind the object that script sees is the wrapper that every other interface already has: the DOM object in its native data, the properties of `[LegacyUnforgeable]` members as its own properties (issue 16), and the realm's prototype object as its prototype. Script puts expando properties on it (`list.foo = 1` makes `foo` on the target), and the internal methods look there last. That is SpiderMonkey's expando object without a third object and without a reserved slot, and it is why `Document`, `HTMLDocument` and `XMLDocument`, which have named properties and unforgeable members, needed nothing more than issue 16 and this issue together.

**The object is a host object, not a `Proxy`** (issue #1998). Its internal methods are Rust functions (`Exotic` of our fork's topic `host-objects`, as for a window proxy) that run WebIDL's algorithms for a legacy platform object over the interface's table. Until then it was a `Proxy` of ECMAScript with eight generated traps. Every read then made a list of arguments, called the trap as a function of script's and checked the invariants of a proxy, and a read of what the interface does not answer itself, `list.length` above all, went through `Reflect.get` as well. Section 5 has the figures.

**The methods run in the realm of the object.** A trap was a function of the realm that made the object. An internal method runs in the realm that asks. The interface's operations make things (the wrapper of a node that no script has seen yet), and these belong to the realm of the object, so each method enters that realm first. `the_operations_run_in_the_realm_of_the_object_whoever_asks` tests it.

**The algorithm is library.** The generator writes the table and the operations. What WebIDL says for [[GetOwnProperty]], [[Set]], [[DefineOwnProperty]], [[Delete]], [[OwnPropertyKeys]], [[Get]], [[HasProperty]] and [[PreventExtensions]] of a legacy platform object is in `js::dom::proxy`, once, tested once (`preck/js/tests/dom_proxies.rs`). The other methods are those of the target.

**Key order is the standard's:** the indices of the indexed getter in ascending order (`0..length`), then the supported names that are visible (a name that the object's own properties already have is not listed twice, and `[LegacyUnenumerableNamedProperties]` hides the names from `Object.keys`, `for...in` and `JSON.stringify` but not from `Object.getOwnPropertyNames`), then the target's own properties in their order.

**`[LegacyOverrideBuiltIns]`:** a supported name hides a property of the prototype chain (`names.item` is the name and not the method) only for interfaces that have the attribute; for the others the chain wins. The object's own properties win in both cases (the standard's "named property visibility algorithm"). Where an interface has no named setter a supported name cannot be redefined: `Object.defineProperty` for it throws a `TypeError`, as the standard has it.

**No invariants of a `Proxy`.** `Object.defineProperty(list, 0, { value: x, configurable: false })` on an interface with an indexed setter calls the setter, as WebIDL says; a `Proxy` had to refuse it. `Object.preventExtensions(list)` is refused, as WebIDL says too. `a_long_script_over_every_trap_meets_no_invariant` runs `get`, `set`, `has`, `Reflect.*`, `Object.keys`, `values`, `entries`, `getOwnPropertyNames`, `JSON.stringify`, `for...in`, `Object.assign` and spread, `isFrozen` and `isSealed` over every key of four interfaces, and a single uncaught `TypeError` fails it.

**A circle of prototypes is refused** (issue [#2030](https://github.com/preck-dev/project-sisu/issues/2030)), as on SpiderMonkey. ECMAScript's `OrdinarySetPrototypeOf` follows the new chain and refuses if it meets the object itself, but it ends its look at an object whose [[GetPrototypeOf]] is not the ordinary one. For these objects it is the ordinary one by WebIDL, only written here, because the prototype is the target's. So `prototype_if_ordinary` (our fork's topic `host-prototype-circle`) gives it to that look, and `set_prototype_of` looks for the object itself, which the target does not know. The named properties object of a window is on the way in the same manner; it is no `Proxy` any more for this. A window and a `Location` are not: HTML gives them a [[GetPrototypeOf]] of their own, and SpiderMonkey ends its look there too.

## 3. `unwrap_dom` sees through the proxy

A method called on the proxy (`list.item(0)`) has the object in front as its `this`, and the DOM object is in the wrapper behind it. `proxy_target` reads the target from the object's data, which runs no script, so `unwrap_dom::<T>(object)` is the same function for such an object as for a plain wrapper plus one look at the data, and `wrapper_world`, `wrapper_realm` and the generated entry points (`generic_method`, `generic_getter`) work unchanged. A method called on the *target* has the same effect (it is the wrapper), and one called on the proxy of another interface is `T`'s own `TypeError`. These are tested by `a_method_called_on_the_proxy_finds_its_object` and `the_wrappers_of_one_interface_share_nothing_that_script_puts_on_them_and_survive_collection`.

## 4. `DOMProxyShadowsResult`

SpiderMonkey's `DOMProxyShadows` hook is a hint to its JIT: whether the proxy shadows a property of its prototype, so that a `get` can skip the trap when it does not. It is a performance feature of one engine's compilers and a different engine has no use for it; Boa has no compiler to tell. The question it answers (does the object itself have this property, before the prototype chain is asked?) is asked by the code as it runs: `named_property_visible` is the whole of it. **It is not needed**, and `proxyhandler.rs` says so in its table of what is not matched.

## 5. The cost of a read

`measure/proxy_reads.rs` (an example of `preck-js`; run it with `cargo run --release -p preck-js --no-default-features --features boa --example proxy_reads`, which is not a step of any workflow, so it has no row in [`docs/checks.md`](../../checks.md)) reads `o[i & 7]` a million times from a script loop, in the realm of a page, for a list that has an indexed getter and for the same eight strings in a plain array and in an ordinary object, with the cost of the loop itself taken away. Median of five runs, release build, in nanoseconds for each read. Before and after [#1998](https://github.com/preck-dev/project-sisu/issues/1998) ran one after the other on one machine, which had other work too: the array and the object, which the change does not touch, differ by 15 to 18 %.

| subject | as a `Proxy` | as a host object |
| --- | ---: | ---: |
| `plain[i & 7]` (an array) | 65.9 | 75.8 |
| `object[i & 7]` (an ordinary object with eight keys) | 74.4 | 87.7 |
| `list[i & 7]`, the indexed getter finds it | 259.5 | 248.4 |
| `list[8 + (i & 7)]`, an index that the getter does not support, so the prototype chain is asked | 330.0 | 267.7 |
| `list.mark`, an expando property | 223.5 | 212.4 |
| `list.size`, an attribute of the prototype object, as `length` is | 519.6 | 417.4 |

**An attribute and a miss cost about 20 % less. An index and an expando differ by less than the noise.** A read of an index is 3.3 times a read of a plain array; 50 was the threshold for making these objects host objects, so it was not this figure that asked for the change but a loop that reads `length` each time round.

What this does not measure is what the getter itself does for a real interface, and memory: such an object is one more for each wrapper.

### In the browser

The six tests `dom/nodes/NodeList-static-length-getter-tampered-*.html` read a list of 100 elements in loops, the first three with `list.length` and `list[j]` about 76 million times. The limit of the test run is 60 s; a browser that does not answer 12 s after it is written down as `CRASH`. The largest process had 1.1 GB, so memory does not end them.

| build | before | after |
| --- | --- | --- |
| release, `-1` | 110.9 s | 69.6 s, `TIMEOUT`, its subtest passes |
| release, `-2` | not measured | 63.7 s, `TIMEOUT`, its subtest passes |
| release, `-3` | 107.6 s | 71.9 s, `TIMEOUT` |
| release, `-indexOf-1`, `-2`, `-3` | not measured | 37.3 s, 30.8 s and 32.2 s, `OK`, they pass |
| debug, all six | `CRASH` at 72 s | `CRASH` at 72 s |

**In a debug build it is not the list but every read of the DOM.** A read there costs (one run of a million reads, the loop of 45 ns not taken away):

| `array[7]` | `list[7]` | `list.length` | `div.nodeType` | a turn of the test (`length` and an index) |
| ---: | ---: | ---: | ---: | ---: |
| 72 ns | 3,994 ns | 5,059 ns | 4,486 ns | 9,642 ns |

`nodeType` of an element, which has no indexed properties, costs as much as the list. At 9.6 µs a turn, 76 million turns take about 12 minutes; in the release build the whole test takes 69.6 s, less than 1 µs a turn. A debug build optimises Boa and `preck-js` (`[profile.dev.package.*]` in `Cargo.toml`) but not `servo-script` and `servo-script-bindings`, where the generated glue is compiled. The next part tests whether the time goes there.

### A profile of the debug build, and what optimising it gives

For issue [#2030](https://github.com/preck-dev/project-sisu/issues/2030), on GitHub's Linux machines, with the list as a host object. `perf` with the system's clock, over 10 million turns of the test's loop (`length` and an index), by the names of the functions that the samples fell in:

| part | share of the samples |
| --- | ---: |
| Boa's engine (`boa_*`) | 29 % |
| the collector's question whether it is running finalizers (`finalizer_safe`, `GC_DROPPING`) | 16 % |
| `preck-js`, other than rooting | 14 % |
| the generated glue and the DOM (`script_bindings`, `script`) | 13 % |
| hash maps | 7 % |
| rooting and the count of live handles | 7 % |
| small functions of `core`, `alloc` and `std` | 6 % |
| other thread locals, and the rest | 5 % |

The profile is flat: the largest single function has 8 %. Three settings were tried, each with a new build of `servo-script-bindings`, `servo-script` and what needs them, without a cache. The reads are the median of three runs of a million; each build was timed once. The first two columns come from one machine and the last two from another, on which the empty loop was up to 30 % slower.

| | as it is | `servo-script-bindings` at 3 | that, and `servo-script` at 1 | that, and `servo-script` at 2 |
| --- | ---: | ---: | ---: | ---: |
| `list[7]` | 1,097 ns | 1,071 ns | 447 ns | 368 ns |
| `list.length` | 939 ns | 891 ns | 690 ns | 659 ns |
| `div.nodeType` | 1,004 ns | 944 ns | 713 ns | 651 ns |
| a turn of the test | 2,129 ns | 2,090 ns | 1,273 ns | 1,140 ns |
| build | 168 s (163 s on the other machine) | 163 s | 387 s | 468 s |
| largest process of the build | 6.6 GB (7.2 GB) | 7.4 GB | 8.5 GB | 9.3 GB |
| `-1`, `-2`, `-3` | `CRASH` at 72 s | `CRASH` at 72 s | `CRASH` at 72 s | `CRASH` at 72 s |
| `-indexOf-1`, `-2`, `-3` | `CRASH` at 72 s | `CRASH` at 72 s | `TIMEOUT` at 64 s, the subtest passes | `OK` at 49 s |

These reads cost a quarter to a fifth of those in the table before; why was not measured.

**No setting was taken.** Optimising the crate of the generated glue alone gains 2 to 6 %, so it is not the cause. With `servo-script` optimised too, a read costs 27 to 66 % less, but a build after a change in the DOM takes 2.4 to 2.9 times as long, for everybody and not only on Boa, to mend three tests of six at most. The other three would need more: at 1.14 µs a turn, 76 million turns are 87 s, and the limit is 60 s. So the six tests stay in `tests/boa/wpt/failures/dom/nodes.txt`, whose runs use a debug build.

## 6. How it is tested

- **`preck/js/tests/dom_proxies.rs`** (28 tests, Boa, with and without `gc-stress`): four model interfaces (an indexed getter and setter, a named getter, setter and deleter, both kinds with `[LegacyUnenumerableNamedProperties]` and no setters, and `[LegacyOverrideBuiltIns]`) over `js::dom::proxy` with tables written as the generator writes them. Reading, key order, `in`, `hasOwnProperty`, own property descriptors, setting, deleting, `defineProperty`, expando properties, prototype-chain shadowing, strict mode, the invariants, a method and a getter called on the proxy, collections that keep the objects alive, and a long script over every trap. Each test runs on a thread of its own and ends with no wrapper alive.
- **`components/script_bindings/tests/generator_tests/proxies.rs`** (6 tests, Boa, with and without `gc-stress`): `TestIndexed` and `TestNamed`, written by hand in the text that the generator writes over `generic_proxy_*` of `boa/proxyhandler.rs`: the five functions, the table and `create_proxy_handler`, in a page of the test build.
- **`codegen/tests/test_boa.py` `ProxyTests`** (9 tests) and the goldens of `TestIndexed`, `TestNamed` and `TestOverride`: the generated text itself, and that the 36 proxies of the real set have it and `Location` says `6e`.

## 7. What was left

- **The observable arrays** (`observablearray.rs`, 666 lines; the one `adoptedStyleSheets` attribute of the `DocumentOrShadowRoot` mixin, which `Document` and `ShadowRoot` both have) went to a pull request of their own, as issue 20's size rule says, because this one was over 2,000 lines. They are in [observable-arrays.md](observable-arrays.md).
- **`Location`** is cross-origin and keeps its note `6e`; so do `Window` and `DissimilarOriginWindow`.
