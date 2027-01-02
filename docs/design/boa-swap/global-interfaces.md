<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Boa: global interfaces and namespaces

- **Issue:** [#316](https://github.com/Preckster/project-sisu/issues/316), issue 22 of [milestone 3](milestone-3.md)
- **Where:** `components/script_bindings/codegen/boa.py` (`CGBoaWrapGlobal`, `has_entry_points`), `components/script_bindings/boa/{interface,utils}.rs`, `preck/js/src/boa/{jobs.rs,dom/wrap.rs}`, the test build `tests/generator_tests/globals.rs`

Step g of the plan: the 8 interfaces with `[Global]` and the 6 namespaces of the real set (10 declarations of them, with the test set's). A global is the one DOM object whose wrapper is not made from a prototype but is the object of a new realm; a namespace is an ordinary object with static members.

## The global

| Job | SpiderMonkey | Boa |
|---|---|---|
| the generated `Wrap` | `create_global_object` makes a `JSClass` global with reserved slots, then enters its realm | `create_global_object` (`boa/interface.rs`) makes a realm, whose global object **is the wrapper** of the DOM object, and enters it |
| the global object | the instance of the class `JSCLASS_DOM_GLOBAL` | an ordinary object that carries the `WrapperData` of any wrapper, made by the host hook `create_global_object` (`jobs.rs`): `MaybeUnreflectedDom::reflect_as_global` puts the DOM object in `Hooks.pending_global` for the one call that `Context::create_realm` makes, because that call takes no argument |
| what makes the realm a world | `JS_SetReservedSlot` and the class's `global` bits | `install_world(cx, number)` and `set_world_exposure(cx, exposure)`; the number is `PAGE_WORLD` for every page global and worker global (decision D6 of milestone 4: same-origin windows share one wrapper for a DOM object), and the next on the thread for an isolated world (`reflect_as_isolated_global`; a number is never given twice) |
| the interface objects | the lazy hooks `resolve_global`, `may_resolve_global` and `enumerate_global`, filled on first use | `defer_all_exposed_interfaces::<D>`, which `Wrap` runs, gives the global object internal methods that make an interface when a script first names it ([`late-interfaces.md`](late-interfaces.md)) |
| the prototype | `JS_SetPrototype`, then `JS_SetImmutablePrototype` | `set_global_prototype`; the global object itself stays ordinary, because script reaches a window only through its `WindowProxy`, which refuses a new prototype (issue #1011) |
| the separate `this` | `WindowProxy`: `this` of the global's code is the proxy, not the global object | **a window's global only** (issue 6 of milestone 4): `create_global_object` asks `MaybeUnreflectedDom::reflect_as_window_global` for the global of a `Window` (`Globals::WINDOW`), which has the host hook `create_global_this` (`jobs.rs`) make a plain object for the realm's `this`, pointed at the global object (`js::dom::window_proxy_object`, `window_proxy_target`, `set_window_proxy_target`; `preck/js/src/boa/dom/window_proxy.rs`). `script`'s `WindowProxy::new` makes that object the wrapper of the browsing context. Any other global (a worker's, a worklet's) is its own `this`, as Boa's default has it. The object has no traps: what a proxy does, and a `this` that is one proxy for every `Window` of a browsing context, is 6e's (`host-objects`) |
| the global's members | defined on the global object, not on the prototype object (WebIDL: members of a global interface) | `define_global_properties(cx, global, MEMBERS, CONSTANTS, UNFORGEABLE_MEMBERS)`: the members, then the constants, then the `[LegacyUnforgeable]` members (not configurable), as properties of the global object. No holder is made for a global |
| `trace_global` | traces the reserved slots | none: Boa's collector traces the object and its `WrapperData`; the tables are the world's (`world.rs`) |
| `this` of a plain call | the global of the function's realm | `this_or_global` in `boa/utils.rs`: null or undefined is the global of the realm that is running, in the entry point of every member (`unwrap_this`, `unwrap_this_leniently`) |

### What replaced each lazy hook

| Hook | Replaced by |
|---|---|
| `resolve_global` | `make` of the late names of the global (`js::dom::defer_interfaces`) |
| `enumerate_global` | `waiting` of the same: the names are listed and no interface is made |
| `may_resolve_global` | nothing is needed: the engine keeps no absence for such an object |
| `trace_global` | the engine's tracing of the global object |

### What was a stub (D11, marked `6e`)

Until milestone 6e: the traps of the `WindowProxy`, a `WindowProxy` for a browsing context of another script thread (`WindowProxy::new_dissimilar_origin`) and the cross-origin `Location` and `DissimilarOriginWindow`. 6e has built them, and no stub marked `6e` is left (`docs/design/boa-swap/milestone-3.md` section 6 counted them). `Window`'s named properties were one of these until issue #632 (milestone 5): see `preck/js/src/boa/dom/named_properties.rs`.

### Known limits for milestone 4: the page world (settled in issue 5)

**Settled in milestone 4, issue 5 (D6 of [`milestone-4.md`](milestone-4.md)).** Until then the world number of a global came from `next_global_world`, a counter of its own on each thread, so a second `Window` on a script thread (a same-origin iframe, or the next document after a navigation) would have been world 1, 2 and so on, its objects' wrappers would have sat in the world's side table, `Reflector::get_jsobject` (which reads the page slot) would have been null for them, and same-origin frames would not have shared wrappers, which they do in a browser. In [`boa-swap.md`](boa-swap.md) §4.7 a world is an *isolated* world of one page, which is not what a frame of the same origin is. Now:

- **Every page global and every worker's global is `PAGE_WORLD`** (`MaybeUnreflectedDom::reflect_as_global`). Two same-origin windows on one thread are two realms of one world: a DOM object has one wrapper for both (a node adopted from one document into the other keeps it), and `get_jsobject` is not null for the objects of either.
- **Only an isolated world has a number of its own**: `reflect_as_isolated_global` (a content script's realm, milestone 9) takes the next number of a counter that starts at 1, in place of `next_global_world`.
- **A wrapper's prototype is the realm's**: a wrapper is made with the prototypes of the realm that is current when it is made, which is the realm of the global that the object was reflected in (`reflect_in` enters it), and it is then the object's one wrapper for every realm of the world. Two realms of one world have two sets of prototypes, so a node that is reflected in the first window has that window's `Node.prototype` when the second window reads it.
- **The principals of a realm are in its host data** (`script_bindings::principals`, `js::dom::set_world_principals`), as `SetRealmPrincipals` keeps them in a realm of SpiderMonkey's; `Window::new` and `Window::update_jsprincipals_from_document` write them.

Checked by `tests/generator_tests/page_world.rs` (two windows, a node, an isolated world, the principals) and `globals.rs`. What is left: frames of different origins share `PAGE_WORLD` too, and meet only at `WindowProxy` and `Location`, which is milestone 6e's.

**Found when the glue first ran (issue 18 of milestone 4, [`milestone-4-glue.md`](milestone-4-glue.md)).** `Window.document` was not defined on a window's global because `unforgeable_issue` made every unforgeable member of an interface with cross-origin members wait for 6e, the global's own `Wrap` included; it is defined now, and `window`, `self`, `location` and `top` remain 6e.

### The `WindowProxy` as a plain object, until milestone 6e (issue 6 of milestone 4)

This is how milestone 4 left it; the limits below that milestone 6e has lifted are history. A page without script needs a `WindowProxy` for each browsing context and nothing that a proxy does, so on Boa it is an ordinary object, and everything that makes it a proxy is stubbed for 6e (`host-objects`):

- **It is made with the realm.** Boa takes a realm's `this` from the host when the realm is made and cannot change it, so the global of a `Window` is made with `MaybeUnreflectedDom::reflect_as_window_global`, which has the hook `create_global_this` make an object that points at the global object. `WindowProxy::new` takes that object (`window_proxy_object`: once for each realm) and makes it the page world's wrapper of the browsing context (`Reflector::init_reflector`, as SpiderMonkey's text does for its proxy).
- **It has no traps.** `window.document` read through `this`, a name that a frame of another origin may read, the frames as indexed properties and the named properties object (made since issue #632) were not there. No script runs before milestone 5, so nothing asks.
- **`globalThis` stays the global object.** Boa defines `globalThis` from the realm's `this`, so it would have been the plain object, with none of the global's properties; `install_window_this` defines it again as the global object, as it is for any other realm. What script sees differs from a browser's in one place: `this` of global code (and of a sloppy function called with no `this`) is the plain object and not `globalThis`, where a browser has one object, the proxy, that forwards to the `Window`. Milestone 5 meets it first (a script that reads `this.foo` at its top level); the forwarding object is 6e's.
- **Navigation replaces the `Window` it points at** (`set_window_proxy_target`, from `WindowProxy::set_window`) and the proxy keeps its identity. The realm of the new `Window` has an object of its own for its `this`, which points at the new window too and is not the browsing context's proxy; one proxy as the `this` of every `Window` of a browsing context needs the engine to let the host change a realm's `this`.
- **A `WindowProxy` is not read back from a value** (`windowproxy_from_handlevalue`, `unwrap_dom`): the object's data is its target, not the DOM object.
- **A `WindowProxy` for a browsing context of another script thread** (`WindowProxy::new_dissimilar_origin`) is a stub marked `6e`.

Checked by `tests/generator_tests/window_proxy.rs`: the object is the `this` of the window's realm and points at the window, a second window has its own, navigation replaces the target, and the global of a worker and the realm of the runtime have none.

## Exposure

`[Exposed=...]` of an interface is checked against the world's exposure, the `Globals` bits that `Wrap` passes to `create_global_object`. A worker's or worklet's global exposes the interfaces that say `Exposed=*` or name it, and nothing else; a global that is a `Window` has no `DedicatedWorkerGlobalScope` and a worker has no `Window`. The test build has a window and a second global, `TestWorkerGlobalScope` (`Global=(Worker,TestWorker)`), for it.

## Namespaces

A namespace is `create_namespace_interface_objects` with a `NamespaceInit { members, constants, constructor_name, name }`: an ordinary object whose prototype is an empty object of its own (and that one's is `Object.prototype`), with the members as writable, enumerable and configurable properties, and `Symbol.toStringTag` the name. It is a non-enumerable property of every global that exposes it. The entry point of a member reads the DOM object of the current realm's global (`D::GlobalScope::from_current_realm`), so a member that is called detached still finds the global of its own realm.

## Checked by

`generator_tests/globals.rs` (hand copies of the generated text, run on Boa and under `gc-stress`; the page there is a global that `Wrap` made), `test_boa.py` (`GlobalTests`, and the goldens of the small set), and the stub count (`docs/design/boa-swap/measure/stub_count.py`).
