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

## 3. `unwrap_dom` sees through the proxy

A method called on the proxy (`list.item(0)`) has the object in front as its `this`, and the DOM object is in the wrapper behind it. `proxy_target` reads the target from the object's data, which runs no script, so `unwrap_dom::<T>(object)` is the same function for such an object as for a plain wrapper plus one look at the data, and `wrapper_world`, `wrapper_realm` and the generated entry points (`generic_method`, `generic_getter`) work unchanged. A method called on the *target* has the same effect (it is the wrapper), and one called on the proxy of another interface is `T`'s own `TypeError`. These are tested by `a_method_called_on_the_proxy_finds_its_object` and `the_wrappers_of_one_interface_share_nothing_that_script_puts_on_them_and_survive_collection`.

## 4. `DOMProxyShadowsResult`

SpiderMonkey's `DOMProxyShadows` hook is a hint to its JIT: whether the proxy shadows a property of its prototype, so that a `get` can skip the trap when it does not. It is a performance feature of one engine's compilers and a different engine has no use for it; Boa has no compiler to tell. The question it answers (does the object itself have this property, before the prototype chain is asked?) is asked by the code as it runs: `named_property_visible` is the whole of it. **It is not needed**, and `proxyhandler.rs` says so in its table of what is not matched.

## 5. The cost of a read

`measure/proxy_reads.rs` (an example of `preck-js`; run it with `cargo run --release -p preck-js --no-default-features --features boa --example proxy_reads`, which is not a step of any workflow, so it has no row in [`docs/checks.md`](../../checks.md)) reads `o[i & 7]` a million times from a script loop, in the realm of a page, for a list that has an indexed getter through the library's proxy and for the same eight strings in a plain array and in an ordinary object, with the cost of the loop itself taken away. Median of five runs, release build, in the team's build container:

| subject | ns for each read, net | against a plain array |
| --- | --- | --- |
| `plain[i & 7]` (an array) | 56.5 | 1.0 |
| `object[i & 7]` (an ordinary object with eight keys) | 78.5 | 1.4 |
| `list[i & 7]`, the proxy with an indexed getter | 337.6 | **6.0** |
| `list[8 + (i & 7)]`, an index that the getter does not support, so the prototype chain is asked | 529.1 | 9.4 |
| `list.mark`, an expando property of the proxy | 508.6 | 9.0 |

**A read through the proxy costs 6.0 times a read of a plain array and 4.3 times a read of an ordinary object; 50 was the threshold.** The threshold is not passed by a factor of eight, so **`host-objects` stays where it is.** Most of the 337.6 ns is the trap's own work (a native function call, `Reflect`-free path for an index, `unwrap_dom`, the conversion of the result) and a miss or an expando read adds the `Reflect.get` hand-over to the target (170 to 190 ns). What this does not measure is the cost of what the getter itself does for a real interface (a layout query for `NodeList`, say) and the cost of memory: a proxy is one more object for each wrapper, plus one property. The memory figure for the 36 interfaces' wrappers is not measured here; the number of such wrappers in a page is small compared with the number of `Element`s, which are not proxies.

## 6. How it is tested

- **`preck/js/tests/dom_proxies.rs`** (22 tests, Boa, with and without `gc-stress`): four model interfaces (an indexed getter and setter, a named getter, setter and deleter, both kinds with `[LegacyUnenumerableNamedProperties]` and no setters, and `[LegacyOverrideBuiltIns]`) over `js::dom::proxy` with traps written by a macro as the generator writes them. Reading, key order, `in`, `hasOwnProperty`, own property descriptors, setting, deleting, `defineProperty`, expando properties, prototype-chain shadowing, strict mode, the invariants, a method and a getter called on the proxy, collections that keep the objects alive, and a long script over every trap. Each test runs on a thread of its own and ends with no wrapper alive.
- **`components/script_bindings/tests/generator_tests/proxies.rs`** (5 tests, Boa, with and without `gc-stress`): `TestIndexed` and `TestNamed`, written by hand in the text that the generator writes over `generic_proxy_*` of `boa/proxyhandler.rs`: the five functions, the table, the eight traps and `create_proxy_handler`, in a page of the test build.
- **`codegen/tests/test_boa.py` `ProxyTests`** (9 tests) and the goldens of `TestIndexed`, `TestNamed` and `TestOverride`: the generated text itself, and that the 36 proxies of the real set have it and `Location` says `6e`.

## 7. What was left

- **The observable arrays** (`observablearray.rs`, 666 lines; the one `adoptedStyleSheets` attribute of the `DocumentOrShadowRoot` mixin, which `Document` and `ShadowRoot` both have) went to a pull request of their own, as issue 20's size rule says, because this one was over 2,000 lines. They are in [observable-arrays.md](observable-arrays.md).
- **`Location`** is cross-origin and keeps its note `6e`; so do `Window` and `DissimilarOriginWindow`.
