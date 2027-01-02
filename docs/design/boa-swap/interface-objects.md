<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Interface objects and prototype objects on Boa: what makes an interface visible in a realm

Issue 10 of [milestone 3](milestone-3.md) (step a, interface objects; decisions D5 and D7). Issue 9 ([`script-bindings-members.md`](script-bindings-members.md)) made the members of an interface. This issue makes the interface itself: the objects that script reaches by name (`Node`) and by chain (`Node.prototype`), in every realm that needs them, and the conditions that decide whether it does.

## What is written

For every interface that has an interface object or a prototype object, every namespace and every callback interface that has constants (615 objects in the 589 files; `has_interface_objects` of `codegen/boa.py`), the Boa back end writes, in `Bindings/<Name>Binding.rs` and inside `<Name>_Binding`:

| What | Written as |
| --- | --- |
| the table of constants | `BindingTables::<D>::CONSTANTS: &[ConstantGroup]`: the constants in groups that share a condition, as SpiderMonkey's `sConstants` |
| the conditions | `BindingTables::<D>::CONDITIONS_<n>` (a list of `Condition`s, the text of SpiderMonkey's tables) and `condition_<n>::<D>`, a function that asks `Guard::new(CONDITIONS_<n>, ()).expose::<D>(cx, obj, global)`, which a row of a table points at |
| `GetProtoObject`, `GetConstructorObject` | SpiderMonkey's text (`CGGetProtoObjectMethod`, `CGGetConstructorObjectMethod`): `get_per_interface_object_handle(cx, global, ProtoOrIfaceIndex::ID(..)`/`::Constructor(..), CreateInterfaceObjects::<D>, rval)` |
| `DefineDOMInterface`, `ConstructorEnabled` | SpiderMonkey's text (`CGDefineDOMInterfaceMethod`, `CGConstructorEnabled`) with `is_exposed_in(cx, aObj, Globals::…)`: Boa asks the realm's world, which needs the context |
| `CreateInterfaceObjects` | `CGBoaCreateInterfaceObjects`: the parent's `GetProtoObject` and `GetConstructorObject` first (parents are made before children, as SpiderMonkey's), then `create_interface(cx, global, InterfaceInit { … })`; for a callback interface `create_callback_interface_objects`; for a namespace `create_namespace_interface_objects` |

`InterfaceObjectMapData.json` is the real map now (it was `{}` on Boa): each name, each legacy window alias and each legacy factory function of an interface is a row of its own, with the same two functions as SpiderMonkey's.

## What an interface has in a realm (`js::dom::interface::create_interface`)

- **the prototype object:** an ordinary object whose prototype is the parent interface's prototype object, or `Object.prototype` (`Error.prototype` for `[ExceptionClass]`); the members of the interface (issue 9), the constants, `Symbol.toStringTag` (the interface's name: not writable, not enumerable, configurable) and `constructor` (writable, configurable, not enumerable). The world keeps it under the interface's prototype id (`set_world_prototype`), which is what makes `wrap` work for the interface.
- **the interface object:** a native function that is a constructor, whose prototype is the parent's interface object or `Function.prototype`; `name` and `length` (configurable only), `prototype` (not writable, not enumerable, not configurable), the static members (issue 13) and the constants, and a property of the global (writable, configurable, not enumerable). The world keeps it under the interface's constructor id when the interface has one (it has descendants or an HTML constructor, as SpiderMonkey's `shouldCacheConstructor`), which is what `GetConstructorObject` of a child reads. Until issue 11 it throws `TypeError` (`Illegal constructor`) when called or constructed.
- **a callback interface that has constants** (`NodeFilter`): an ordinary object with the constants and `name`; no prototype object.
- **a namespace:** an ordinary object with the constants and `Symbol.toStringTag`. Its members are issue 22's.
- **an interface with `[LegacyNoInterfaceObject]`:** the prototype object and nothing on the global.

The world (`js::dom::world`) holds both tables and what the realm is exposed as: `WorldData.interfaces` (constructor id to interface object), `WorldData.exposure` (the `Globals` bits, `set_world_exposure`). A second world made with `install_world` has tables of its own, so its objects and its prototypes are its own.

## The conditions

`guard.rs` is shared: `Guard::expose` and `Condition::is_satisfied` are written for Boa now (the markers are gone). They are SpiderMonkey's text except for one function: `is_exposed_in(cx, global, globals)`. SpiderMonkey reads the `global` of the class of the global object; Boa reads what the realm's world was told that it is (`set_world_exposure`), and a realm that was not told exposes nothing (`Globals::contains` is true for the empty set, which the function refuses). `Guard::expose_with` takes the answer to `SecureContext()` as a function, so that a test build that has no `D::GlobalScope` can give its own.

`js::dom::interface` knows nothing of `Globals`, of preferences or of the secure context: a `condition` is a function pointer `fn(&mut JSContext, HandleObject, HandleObject) -> bool`, and what it checks is `guard.rs`'s. A member or a group of constants with a condition is defined in the realms where it holds when the interface is defined; a preference that changes afterwards does not change a realm that exists (SpiderMonkey's tables are read when the interface object is resolved, which is also once).

## Eager definition (D7)

**Not so any more** since [#2679](https://github.com/preck-dev/project-sisu/issues/2679): a realm of the browser makes an interface when a script first names it or one of its objects is first wrapped (`defer_all_exposed_interfaces::<D>`, `js::dom::defer_interfaces`). [`late-interfaces.md`](late-interfaces.md) says how and what it gained. This section is what was decided and measured before. `define_exposed_interfaces` is still there, for the tests of the generated glue.

SpiderMonkey defines no interface object until script asks for its name (a resolve hook on the global, `InterfaceObjectMap`). Boa has no such hook on a global. Every interface that a realm's global exposes is defined when the realm is made: `define_exposed_interfaces` (the map's rows in order; each row's `DefineDOMInterface` makes the parent first and does nothing a second time) and `define_all_exposed_interfaces::<D>` for the generated map. `script`'s realm creation will call the second (milestone 4; the global object itself is issue 22).

**The cost, measured with the real 589 files** (`measure/define_interfaces.rs`, built as `dom_nodes` is). The generated glue is generic over `DomTypes` and cannot run before milestone 4, so the program does what the generated `CreateInterfaceObjects` of each interface does, with the library that the glue calls (`create_interface`), for the **shapes** of the real interfaces: `measure/interface_shapes.py` loads the files as `run.py --engine boa` does (every Cargo feature on, Stylo's `css-properties.json`) and writes `measure/interface_shapes.tsv`, one row for each of the 615 objects: its parent, the globals it is exposed in, whether it has an interface object, its `length`, and its numbers of operations, attributes (and how many have a setter), static members, constants and conditional members. Together they are 2,019 operations, 3,888 attributes (2,474 with setters), 87 static members, 1,051 constants and 969 conditional members. A member is a native function (the same for all: the collector's cost of a function does not depend on its body), a conditional member has a condition that says yes. The tables are made before the clock starts, as the generated ones are constants.

Release build, `AMD Ryzen 7 5800X`, the team's build container (shared with other jobs), seven runs, each a process of its own; median, with the least and the greatest in brackets:

| realm | interfaces defined | define, ms | one collection after it, frees nothing, ms | bytes, `malloc` | bytes, collector | allocations in the collector |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| the page's realm (exposed as `Window`) | 583 | 5.8 (5.6 to 6.0) | 0.5 (0.5 to 0.6) | 4,990,128 | 1,450,792 | 11,515 |
| a second `Window` realm (world 1), after the first | 583 | 6.3 (6.1 to 6.4) | 1.0 (1.0 to 1.0) | 5,072,784 | 1,451,272 | 11,520 |
| a dedicated worker's realm | 197 | 1.7 (1.7 to 1.8) | 1.3 (1.3 to 1.5) | 1,987,984 | 439,528 | 4,085 |

The resident memory grew by 4.9 MB, 4.6 MB and 1.6 MB. That is **10 µs and 8.6 KB for an interface** (2.5 KB of it in the collector, 20 allocations), and about 11.9 MB and 13.8 ms for a page that has a second window realm and a worker.

**The threshold** of the milestone was 20 ms for the page's realm. It is 5.8 ms, 29% of it, with a margin of 3.4 times, so D7 stands. What the figure leaves out, and what could move it:

- the `Guard` of each conditional member: 969 members and constants ask `Guard::expose`, a preference read (`get().get_value(name)`) and a comparison of exposure sets. At a microsecond each that is 1 ms; it was not measured;
- the real interfaces' native functions are the same size as the program's, but `CreateInterfaceObjects` is code that runs once for each of 615 interfaces and is cold: the figure has the same loop for each, which is warm;
- the real `Window` (issue 22) has its own properties on the global, which the 20 ms has to hold as well;
- `set_world_prototype` looks the prototype id up in a list (`WorldData.prototypes`, a `Vec` that is searched): with 583 entries that is 170,000 comparisons, which is inside the 5.8 ms. A map would make it linear; it is not needed at this size.

**What a lazier way would need,** if the figure ever passes the threshold (a worker is 1.7 ms and a page 5.8, so a page with three same-origin iframes would pass 20 ms in all):

1. *A hook on the global object.* The property of an interface on a global is a **data property** (`Object.getOwnPropertyDescriptor(globalThis, 'Node').value`), so a lazy accessor that replaces itself is observable and wrong. What is needed is an engine feature: a lazy data property that is made when it is first read (Boa's `host-objects`, or an exotic global object in `Preckster/boa`, which this milestone does not touch), and `Object.getOwnPropertyNames(globalThis)` has to list the names without making them.
2. *The map of names without the objects:* `InterfaceObjectMapData.json` is already the table that such a hook would read (a perfect hash on the name, 595 rows); `ConstructorEnabled` is already a function that is separate from `DefineDOMInterface`, so the hook can ask it before making the object.
3. *The parent first:* `CreateInterfaceObjects` already makes the parent's objects (`GetProtoObject` of the parent), so defining one interface lazily defines its chain. `wrap` needs the prototype by id, so a wrapper of an interface that script has never named still has to make its prototype object (`world_prototype` returning nothing would be a panic today).

All three are written since #2679.

## The tests

`tests/generator_tests/interface_objects.rs`, in issue 7's build, under `gc-stress` as well. The glue of an interface is written by hand in the text that the generator writes (`DomTypes` is not there on Boa before issue 21), over the DOM structs `EventTarget`, `Node` and `Element` of `structs.rs`, and everything it calls is the library's own:

- the descriptor of every property of an interface object, a prototype object and the global's property; `Symbol.toStringTag`; `prototype` cannot be assigned;
- the chain of `Object.getPrototypeOf` on both objects, `instanceof`, `constructor`, and the prototype of a wrapper;
- the constants on both objects (enumerable, not writable, not configurable), a derived interface seeing them through its chain, strict-mode errors on assignment and on delete;
- an interface that a preference hides (`dom_bluetooth_enabled`): not defined while the preference is off, defined when it is asked again after it is on; a member that a preference hides (`dom_testbinding_enabled`) in a realm made while it is on;
- the conditions (`Satisfied`, `Exposed`, `Func`, `SecureContext`), nine cases against `Guard::expose_with`;
- a realm exposed as another global, and one that was not told what it is: nothing is defined, and its tables have nothing;
- a second world: its own interface objects and prototype objects (never the first's), its own chain, its own table;
- `define_exposed_interfaces` with the child before the parent, a name twice and a hidden interface: each made once, whatever the order;
- a `[LegacyNoInterfaceObject]` interface (a prototype object for `wrap` and nothing on the global), a callback interface with constants and a namespace;
- the objects the world keeps across a collection, and `GetProtoObject` after the global's name was deleted.

## Not written here

`DefineDOMInterface` for a global and the global's own properties (issue 22); the constructor that `new` calls (issue 11); the realm creation that calls `define_all_exposed_interfaces` (milestone 4). Static members of the interface object, unscopables and the legacy window aliases on the global were issue 13's and are written since ([`small-members.md`](small-members.md)): `create_interface` returns the `InterfaceObjects` that `define_unscopables` and `define_legacy_window_aliases` take. Under SpiderMonkey nothing changes: `interface.rs`, `namespace.rs` and `constructor.rs` are what they were, `guard.rs` gains `expose_with` and `is_satisfied_with` (the same text, with the answer to `SecureContext()` as an argument) and makes `Guard` and `Condition` `pub`, `constant.rs` and `js.rs` differ in comments and markers only, and the digest of the generator's output is the same.

Commands:

```sh
python3 docs/design/boa-swap/measure/interface_shapes.py components/script_bindings css-properties.json \
    > docs/design/boa-swap/measure/interface_shapes.tsv
cargo run --release -p preck-js --no-default-features --features boa --example define_interfaces
```
