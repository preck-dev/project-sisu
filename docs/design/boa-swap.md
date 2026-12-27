<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Replacing SpiderMonkey with Boa: the plan

- **Status:** proposed; it becomes the plan when its pull request is merged
- **Date:** 9 December 2026
- **Issue:** [#7](https://github.com/Preckster/project-sisu/issues/7)
- **Builds on:** the roadmap's [Engine](../../ROADMAP.md#engine) section and [decision record 0001](../decisions/0001-servo-fork-layout.md)

The roadmap replaces SpiderMonkey, Servo's JavaScript engine (C++), with Boa for JavaScript and Wasmtime for WebAssembly, both written in Rust. It calls this the largest job in the project. This document breaks the job into ten milestones that can each be built and tested on their own, breaks the first milestone into issues that can be filed as they stand, lists the open risks, and says what evidence would mean the job has hit a wall.

**What was looked at.** Everything below was measured on 9 December 2026 unless a source says otherwise.

| | Version | Commit |
| --- | --- | --- |
| This repository | branch `dev` | `5889985`. Its engine code is Servo's at the baseline `5118b4a`; nothing under `components/` differs. `dev` has since moved to `713e9dc`; the two commits in between change only documents and workflow files. |
| SpiderMonkey | `mozjs` 0.28.0, `mozjs_sys` 153.8.0-0; since 23 December 2026 0.29.2 and 153.9.0-1 (#921) | pinned in `Cargo.toml` and `Cargo.lock` |
| Boa | 0.22.0, released 28 August 2026 | tag [`v0.22`](https://github.com/boa-dev/boa/tree/v0.22), `337a366` |
| Wasmtime | 51.0.1, released 4 December 2026 | tag [`v51.0.1`](https://github.com/bytecodealliance/wasmtime/tree/v51.0.1), `af88975` |

Paths without a link are in this repository. Paths into Boa and Wasmtime link to the tagged source. Line counts are `wc -l` over all `*.rs` files of a directory, tests and comments included. [How the figures were measured](#9-how-the-figures-were-measured) gives the commands, and the directory [`boa-swap/`](boa-swap/) next to this file holds the scripts and the probe they came from.

## In brief

| Question | Answer |
| --- | --- |
| How is the swap made testable step by step? | Through one seam. A crate of ours, `preck-js`, takes the place of the `js` dependency of Servo's four scripting crates. Built one way it passes SpiderMonkey through unchanged; built the other way it offers the same names on top of Boa. Both ways stay buildable until Boa passes the gate in milestone 10. Only then is SpiderMonkey removed. |
| Does this change the roadmap's cost, "no page that uses JavaScript runs until the engine swap is finished"? | It moves it. On `dev` the default build keeps running JavaScript on SpiderMonkey throughout, so other phase 1 work can be tested on real pages. The Boa build runs nothing at first and catches up milestone by milestone. The price is that two back ends must be kept compiling. |
| Why can one crate stand in for SpiderMonkey's? | Because most of Servo's code touches the engine through very few names. 797 of the 1,010 scripting files import from `js`, but the 8 most imported items make up half of all imports, and 587 files import nothing else. Only 49 files import a function of the engine's API. |
| What has to be written anew? | The engine-specific half of the binding generator's output, the 49 files that call the engine directly, the WebAssembly interface, structured cloning, and a small set of changes to Boa itself. |
| Does Boa need changes? | Yes, at least four: a way to define objects with their own internal methods, array buffers over memory that Boa does not own, a way to interrupt running script, and control over when the collector runs. So Boa has to be carried as a fork or patched upstream. Milestone 1 decides how. |
| What did the probes show? | A model of Servo's DOM objects with one wrapper per JavaScript world passed 16 of 16 checks on Boa's collector. Boa, and Wasmtime's interpreter, ran in a process that the kernel forbade to create machine code; Wasmtime's compiler was refused there. On six small kernels Boa took 6 times as long as SpiderMonkey with its compilers switched off, and 54 times as long as SpiderMonkey with them on (Boa built with its default features, as the probe did; built as decision record 0003 pins it, 8 and 67 times, see 2.5). |
| What would mean a wall? | [Section 8](#8-fallback-what-would-mean-a-wall) gives five observations, each tied to a milestone, and separates walls in the port (the roadmap's fallback helps) from walls in Boa itself (it does not). |

## 1. What issue #7 asks for, and where it is

| Issue #7 asks the plan to cover | Where |
| --- | --- |
| Wrappers and memory management rebuilt on Boa's garbage collector | [4.1](#41-wrappers-and-memory), milestone 2 |
| The binding generator, rewritten to emit Boa glue | [4.2](#42-the-binding-generator), milestone 3 |
| The difficult files: window proxies, streams, promises, modules, typed arrays | [4.3](#43-the-difficult-files), milestone 6 |
| What Boa lacks: structured cloning | [4.4](#44-structured-cloning), milestone 6d |
| What Boa lacks: WebAssembly through Wasmtime, with a bridge for calls, shared memory and shared objects | [4.5](#45-webassembly-through-wasmtime), milestone 8 |
| What Boa lacks: a security boundary between realms, built from proxies | [4.6](#46-the-boundary-between-realms), milestone 6e |
| Groundwork for extensions: two isolated JavaScript worlds on one page | [4.7](#47-two-worlds-on-one-page), milestones 2 and 9 |
| Sandbox constraint: content processes that forbid creating new machine code | [4.8](#48-no-new-machine-code), milestones 1, 8 and 10 |
| Testing during the swap, including Web Platform Tests and Test262 | [4.9](#49-testing-during-the-swap) and every milestone's check |
| Fallback: what evidence would mean phase 1 has hit a wall | [8](#8-fallback-what-would-mean-a-wall) |
| An ordered list of milestones, each with its own acceptance check | [5](#5-milestones) |
| The first milestone broken down into proposed issues | [6](#6-the-first-milestone-as-issues) |
| Open risks, each with what would resolve it | [7](#7-open-risks) |

## 2. What was measured

### 2.1 Servo's scripting layer

**Size and containment.** Four crates depend on SpiderMonkey, as phase 0 found: `components/script`, `script_bindings`, `script_webcrypto` and `script_webgpu`.

| Crate | Rust files | Lines |
| --- | --- | --- |
| `components/script` | 879 | 294,386 |
| `components/script_bindings` | 48 | 13,533 |
| `components/script_webcrypto` | 37 | 22,253 |
| `components/script_webgpu` | 46 | 9,645 |
| **The four together** | **1,010** | **339,817** |
| All of `components/` | 1,631 | 572,424 |

Outside the four, SpiderMonkey is named only by two macro crates that write code for them (`components/dom_struct`, `components/jstraceable_derive`) and by servoshell's build script and preferences.

**How the four crates use the engine.** From [`boa-swap/measure/js_surface.py`](boa-swap/measure/js_surface.py):

| | |
| --- | --- |
| Files with a `use js::` statement | 797 of 1,010 |
| Files that never mention the crate | 191 |
| Distinct items imported from `js` | 571, of which 367 are imported by one file only |
| Share of all imports made up by the 8 most imported items | 50% |
| Items needed to reach 80% and 90% of all imports | 104 and 275 |
| Files whose imports all fall within those 8 items | 587 of 797 |
| Files that import a function of the engine's API (from `js::rust::wrappers2`, `js::rust::wrappers` or `js::glue`) | 49 |

The eight items are `JSContext` (689 files), `HandleObject` (300), `NoGC` (155), `HandleValue` (82), `CurrentRealm` (82), `JSObject` (77), `UndefinedValue` (76) and `Heap` (74). Seven of them are a token that says "script may run here", handles to values the collector knows about, and the type of an object; the eighth makes the value `undefined`. Of the 571 items, 447 are functions and types of the engine's C++ interface (203 from `js::rust::wrappers2`, 199 from `js::jsapi`, 45 from `js::glue`), and those are concentrated in few files.

This agrees with phase 0's reading that the layer is shallow, and sharpens it: the layer is shallow because it is written against a small vocabulary, and that vocabulary can be supplied by something other than SpiderMonkey.

**The interface definitions.** From [`boa-swap/measure/webidl_stats.py`](boa-swap/measure/webidl_stats.py), which runs the WebIDL parser the tree already carries over `components/script_bindings/webidls`, with every optional feature kept in. The counts are of what the parser hands the generator: a member of a mixin is counted once for each interface that includes it, and a member that cannot be redefined once for each descendant interface. The CSS property attributes that the build adds from the style system's output are left out.

| | Count |
| --- | --- |
| WebIDL files (18,970 lines) | 589 |
| Interfaces | 619, of which 337 have a parent and 241 a constructor |
| Namespaces; interface mixins | 10; 69 |
| Dictionaries (members) | 334 (1,121) |
| Enums; callback functions; callback interfaces | 152; 43; 3 |
| Attributes | 2,973, of which 1,498 read-only |
| Operations (signatures, overloads counted) | 2,116 (2,240) |
| Constants | 1,051 |
| Distinct union types | 107 |
| Interfaces with indexed or named properties | 32 |
| Global interfaces | 8 |
| Interfaces with members that other origins may reach | 3: `Window`, `Location`, `DissimilarOriginWindow` |
| Interfaces marked serialisable; transferable | 15; 6 |
| Iterable, maplike and setlike declarations | 9, 3 and 6 |

The roadmap speaks of "589 interface definitions". The figure is the number of files; they define 619 interfaces.

In the signatures of those attributes, operations and dictionary members, these kinds of type occur: numbers and booleans 3,466 times, strings 1,749, interfaces 1,716, callback functions 746, unions 378, dictionaries 346, sequences 292, enums 287, `any` 250, promises 180, array buffers and typed arrays 173, `object` 147, records 40.

**The binding generator.** The roadmap's "about 44,000 lines of Python" is everything under `components/script_bindings` that ends in `.py`: 44,491 lines in 114 files. It is three things:

| Part | Where | Lines |
| --- | --- | --- |
| The generator itself | `codegen/codegen.py` (10,422 lines, 130 classes), `codegen/configuration.py` (742), `codegen/run.py` (244) | 11,408 |
| Its settings | `codegen/Bindings.conf` | 2,310 |
| The WebIDL parser, from Mozilla, with its tests | `third_party/WebIDL/` (84 files; the parser, `WebIDL.py`, is 9,697 lines) | 22,589 |
| The parsing library it uses | `third_party/ply/` (27 files) | 10,494 |

Only the first row writes SpiderMonkey glue. The parser and its library do not know which engine is used.

**What the generator writes.** In a debug build of `dev` it wrote 2,299 Rust files with 839,897 lines, more than all the hand-written code in `components/`. 780,551 of those lines are the per-interface bindings. They contain 10,462 `unsafe extern "C"` functions (the entry points SpiderMonkey calls), 62,181 mentions of `JSJitInfo` (tables for SpiderMonkey's compilers), and 628 traits named `…Methods`, one per interface, which the DOM code implements. The DOM code holds 466 `impl …Methods<crate::DomTypeHolder> for` blocks. A trait such as `NodeMethods` mentions the engine only through `JSContext`, `NoGC` and `DomRoot`:

```rust
fn GetFirstChild(&self, ) -> Option<DomRoot<D::Node>>;
fn SetNodeValue(&self, r#cx: &mut JSContext, r#value: Option<DOMString>) -> ErrorResult;
fn CompareDocumentPosition(&self, r#cx: &NoGC, r#other: &D::Node) -> u16;
```

**Wrappers and memory.** Occurrences in the four crates:

| What | Occurrences | Files |
| --- | --- | --- |
| `#[dom_struct]`, the mark of a DOM object's struct | 613 | 609 |
| `Dom<`, a reference from one DOM object to another | 665 | 264 |
| `MutNullableDom<` | 342 | 142 |
| `DomRoot<`, a reference held on the stack | 2,732 | 697 |
| `rooted!(`, a JavaScript value held on the stack | 698 | 122 |
| `Heap<`, a JavaScript value held in a struct | 130 | 67 |
| Calls to `reflect_dom_object` and `reflect_dom_object_with_proto`, where a DOM object gets its wrapper | 429 | 402 |
| `JSTraceable`, the trait that tells the collector what a struct holds | 635 | 258 |
| `#[no_trace]` | 673 | 239 |
| `LayoutDom<`, how layout reads the DOM | 108 | 40 |
| `Trusted<`, a reference that may cross threads | 79 | 36 |
| `unsafe` blocks, functions and impls | 1,362 | 118 |

The rules these types rely on are checked by `crown`, a compiler plug-in in `support/crown` (36 files, 2,161 lines).

**The difficult files.**

| Area | Files | Lines |
| --- | --- | --- |
| Window proxies and named properties | `components/script/dom/window/windowproxy.rs`, `components/script/window_named_properties.rs` | 2,092 and 281 |
| Proxy handlers shared by all bindings | `components/script_bindings/proxyhandler.rs` | 1,166 |
| Streams | `components/script/dom/stream/` (23 files) | 14,715 |
| Promises and the job queue | `components/script/dom/promise/` (3 files), `components/script/runtime/job_queue.rs` | 825 and 343 |
| Scripts and modules | `components/script/scripting/` (6 files; `script_module.rs` is 1,225, `import_map.rs` 728, `module_loading.rs` 633) | 3,180 |
| Typed arrays and buffers | `components/script_bindings/buffer_source.rs` | 999 |
| Structured cloning | `components/script/dom/bindings/structuredclone.rs`, `components/script_bindings/structuredclone.rs` | 794 and 126 |
| The engine's set-up and hooks | `components/script/runtime/script_runtime.rs` | 1,510 |

**Three things found on the way that the plan uses.**

- Servo can already run SpiderMonkey with every compiler off: the preference `js_disable_jit` (`components/script/engine/init.rs:159`). That gives a like-for-like comparison for an engine without a compiler.
- Every DOM object is created together with its JavaScript wrapper (the 429 calls to `reflect_dom_object` and `reflect_dom_object_with_proto`). A page with no script in it still needs the engine. So nothing renders on Boa before milestone 4, and from milestone 4 pages without script can be compared picture for picture.
- The web platform tests are driven through WebDriver, which runs script in the page (`python/wpt/run.py:83`, product `servo`). The tests cannot report anything on Boa before milestone 5.

### 2.2 Boa 0.22.0

Boa is 394 files and 154,032 lines in its engine crate, with a parser (29,575 lines), a collector (`boa_gc`, 4,305 lines) and a set of web-style APIs (`boa_runtime` and `boa_wintertc`, 10,471 lines together). It is under "Unlicense OR MIT" and needs Rust 1.91; this tree pins 1.99.1.

| Topic | What 0.22.0 has | Source |
| --- | --- | --- |
| Language conformance | 51,225 of 53,578 Test262 tests pass (95.6%); 1,781 are ignored by Boa's settings and 572 fail. No test panics. | [Boa's published results for v0.22](https://github.com/boa-dev/data/blob/main/test262/refs/tags/v0.22/results.json), Test262 at `d86b229` |
| What its Test262 settings leave out | Among others: `Intl.DisplayNames`, `Intl.RelativeTimeFormat`, `Intl.DurationFormat`, explicit resource management, duplicate named groups in regular expressions, the legacy `RegExp` properties, `ShadowRealm` | [`test262_config.toml`](https://github.com/boa-dev/boa/blob/v0.22/test262_config.toml) |
| The collector | One heap per thread. Mark and sweep, the whole heap at once, with the program stopped. It never moves an object. The size at which it runs starts at 1 MiB and cannot be set from outside ("TODO: Add a configure later"). | [`core/gc/src/lib.rs:44-72`](https://github.com/boa-dev/boa/blob/v0.22/core/gc/src/lib.rs#L44-L72), [`:205-225`](https://github.com/boa-dev/boa/blob/v0.22/core/gc/src/lib.rs#L205-L225) |
| What counts as a root | Any handle that the collector does not find inside the heap. Nothing has to be registered. | [`core/gc/src/internals/gc_header.rs:108-110`](https://github.com/boa-dev/boa/blob/v0.22/core/gc/src/internals/gc_header.rs#L108-L110) |
| Handles to a parent type | A handle can be reinterpreted as a handle to another type; tracing and freeing still use the functions of the real type, kept in the allocation. | [`core/gc/src/pointers/gc.rs:278`](https://github.com/boa-dev/boa/blob/v0.22/core/gc/src/pointers/gc.rs#L278), [`core/gc/src/internals/gc_box.rs:7-12`](https://github.com/boa-dev/boa/blob/v0.22/core/gc/src/internals/gc_box.rs#L7-L12) |
| Weak references | `WeakGc`, `Ephemeron`, `WeakMap`; the language's `WeakRef` and `FinalizationRegistry` | [`core/gc/src/lib.rs:38`](https://github.com/boa-dev/boa/blob/v0.22/core/gc/src/lib.rs#L38) |
| Rust data inside an object | `JsObject::from_proto_and_data` with any type that implements `Trace` | [`core/engine/src/object/jsobject.rs:211`](https://github.com/boa-dev/boa/blob/v0.22/core/engine/src/object/jsobject.rs#L211) |
| Objects with their own internal methods | **Not open to an embedder.** The table of internal methods exists, but its module and all its fields are private to the crate. | [`core/engine/src/object/mod.rs:32`](https://github.com/boa-dev/boa/blob/v0.22/core/engine/src/object/mod.rs#L32), [`core/engine/src/object/internal_methods/mod.rs:403-454`](https://github.com/boa-dev/boa/blob/v0.22/core/engine/src/object/internal_methods/mod.rs#L403-L454) |
| Proxies with Rust traps | `JsProxyBuilder`, one native function per trap | [`core/engine/src/object/builtins/jsproxy.rs:129`](https://github.com/boa-dev/boa/blob/v0.22/core/engine/src/object/builtins/jsproxy.rs#L129) |
| Realms | `Context::create_realm` and `enter_realm`; each realm carries host data; the host can supply the global object and a separate `this` for it | [`core/engine/src/context/mod.rs:528-533`](https://github.com/boa-dev/boa/blob/v0.22/core/engine/src/context/mod.rs#L528-L533), [`core/engine/src/context/hooks.rs:172-181`](https://github.com/boa-dev/boa/blob/v0.22/core/engine/src/context/hooks.rs#L172-L181) |
| Jobs and promises | The host supplies the job queue (`JobExecutor`) and is told of unhandled rejections | [`core/engine/src/job.rs:795`](https://github.com/boa-dev/boa/blob/v0.22/core/engine/src/job.rs#L795), [`core/engine/src/context/hooks.rs:106`](https://github.com/boa-dev/boa/blob/v0.22/core/engine/src/context/hooks.rs#L106) |
| Modules | The host loads modules (`ModuleLoader`), fills in `import.meta`, and can make modules from Rust (`SyntheticModule`) | [`core/engine/src/module/loader/mod.rs:148-192`](https://github.com/boa-dev/boa/blob/v0.22/core/engine/src/module/loader/mod.rs#L148-L192), [`core/engine/src/module/synthetic.rs:174`](https://github.com/boa-dev/boa/blob/v0.22/core/engine/src/module/synthetic.rs#L174) |
| Array buffers | An `ArrayBuffer` owns its bytes as a vector; a shared one owns a boxed slice. **Neither can be laid over memory owned by something else.** | [`core/engine/src/builtins/array_buffer/mod.rs:202-205`](https://github.com/boa-dev/boa/blob/v0.22/core/engine/src/builtins/array_buffer/mod.rs#L202-L205), [`core/engine/src/builtins/array_buffer/shared.rs:31-49`](https://github.com/boa-dev/boa/blob/v0.22/core/engine/src/builtins/array_buffer/shared.rs#L31-L49) |
| Stopping running script | **No interrupt.** There are limits on loop iterations, recursion and stack size, and nothing else. | [`core/engine/src/vm/runtime_limits.rs`](https://github.com/boa-dev/boa/blob/v0.22/core/engine/src/vm/runtime_limits.rs) (97 lines) |
| WebAssembly | **None.** "we don't have a Wasm interpreter in place yet" | [`core/engine/src/builtins/array_buffer/mod.rs:625-626`](https://github.com/boa-dev/boa/blob/v0.22/core/engine/src/builtins/array_buffer/mod.rs#L625-L626) |
| Structured cloning | **In `boa_wintertc`, not in the engine, and partial:** see [4.4](#44-structured-cloning) | [`core/wintertc/src/store/mod.rs`](https://github.com/boa-dev/boa/blob/v0.22/core/wintertc/src/store/mod.rs) |
| A debugger | **None.** The `debugger` statement compiles to nothing. | [`core/engine/src/bytecompiler/statement/mod.rs:101`](https://github.com/boa-dev/boa/blob/v0.22/core/engine/src/bytecompiler/statement/mod.rs#L101) |
| Web compatibility switches | The Cargo feature `annex-b` ("additional ECMAScript features for web browsers") and `intl_bundled` are off by default | [`core/engine/Cargo.toml:33-71`](https://github.com/boa-dev/boa/blob/v0.22/core/engine/Cargo.toml#L33-L71) |
| Its own use of the web platform tests | A 450-line runner for tests of the `.any.js` kind, with no page: console, encoding, URL, fetch and timers | [`tests/wpt/src/lib.rs`](https://github.com/boa-dev/boa/blob/v0.22/tests/wpt/src/lib.rs) |

The roadmap says Boa lacks structured cloning. That is true of the engine crate. Since 0.21 the Boa repository also has a `structuredClone` for the language's own types, described in 4.4.

### 2.3 Wasmtime 51.0.1

| Topic | What 51.0.1 has | Source |
| --- | --- | --- |
| An interpreter | Pulley, switched on by the Cargo feature `pulley` and the target `pulley64`. Wasmtime's compiler, Cranelift, turns a module into Pulley bytecode, which is then interpreted. | [`docs/examples-pulley.md`](https://github.com/bytecodealliance/wasmtime/blob/v51.0.1/docs/examples-pulley.md), [`crates/wasmtime/src/config.rs:404`](https://github.com/bytecodealliance/wasmtime/blob/v51.0.1/crates/wasmtime/src/config.rs#L404) |
| Pulley and executable memory | Code compiled for Pulley is flagged `SH_WASMTIME_NOT_EXECUTED`, and a section with that flag is not made executable when it is loaded | [`crates/cranelift/src/obj.rs:86-95`](https://github.com/bytecodealliance/wasmtime/blob/v51.0.1/crates/cranelift/src/obj.rs#L86-L95), [`crates/wasmtime/src/runtime/code_memory.rs:202-210`](https://github.com/bytecodealliance/wasmtime/blob/v51.0.1/crates/wasmtime/src/runtime/code_memory.rs#L202-L210) |
| Pulley's speed | "you should still expect a ~10x order-of-magnitude slowdown relative to native code or Cranelift" | [`docs/examples-pulley.md:80-84`](https://github.com/bytecodealliance/wasmtime/blob/v51.0.1/docs/examples-pulley.md#L80-L84) |
| Pulley's standing | Tier 2 ("More time fuzzing/baking"). It does not support the threads proposal, "because there is no known safe way to implement this with Rust's memory model". | [`docs/stability-tiers.md:96`](https://github.com/bytecodealliance/wasmtime/blob/v51.0.1/docs/stability-tiers.md#L96), [`:342`](https://github.com/bytecodealliance/wasmtime/blob/v51.0.1/docs/stability-tiers.md#L342), [`:358-359`](https://github.com/bytecodealliance/wasmtime/blob/v51.0.1/docs/stability-tiers.md#L358-L359) |
| Compiling ahead of time | `Engine::precompile_module` and `Module::deserialize`; a build without the compiler can still load such modules | [`crates/wasmtime/src/engine.rs:733`](https://github.com/bytecodealliance/wasmtime/blob/v51.0.1/crates/wasmtime/src/engine.rs#L733), [`crates/wasmtime/src/runtime/module.rs:422`](https://github.com/bytecodealliance/wasmtime/blob/v51.0.1/crates/wasmtime/src/runtime/module.rs#L422) |
| Memory supplied by the host | `Config::with_host_memory` with a `MemoryCreator`: the embedder allocates each linear memory and says where it is | [`crates/wasmtime/src/config.rs:1771`](https://github.com/bytecodealliance/wasmtime/blob/v51.0.1/crates/wasmtime/src/config.rs#L1771), [`crates/wasmtime/src/runtime/memory.rs:836-1019`](https://github.com/bytecodealliance/wasmtime/blob/v51.0.1/crates/wasmtime/src/runtime/memory.rs#L836-L1019) |
| Reaching a memory's bytes | `Memory::data_ptr`; for shared memories `SharedMemory::data` | [`crates/wasmtime/src/runtime/memory.rs:509`](https://github.com/bytecodealliance/wasmtime/blob/v51.0.1/crates/wasmtime/src/runtime/memory.rs#L509), [`:1274`](https://github.com/bytecodealliance/wasmtime/blob/v51.0.1/crates/wasmtime/src/runtime/memory.rs#L1274) |
| Host values held by Wasm | `ExternRef::new` takes any value that is `Send + Sync`. Boa's values are neither. | [`crates/wasmtime/src/runtime/gc/enabled/externref.rs:216-218`](https://github.com/bytecodealliance/wasmtime/blob/v51.0.1/crates/wasmtime/src/runtime/gc/enabled/externref.rs#L216-L218) |
| Stopping running Wasm | Epoch interruption | [`crates/wasmtime/src/config.rs:799`](https://github.com/bytecodealliance/wasmtime/blob/v51.0.1/crates/wasmtime/src/config.rs#L799) |
| Proposals | Tier 1 includes reference types, SIMD, tail calls, 64-bit memories, garbage collection and exception handling. Threads is tier 2. | [`docs/stability-wasm-proposals.md`](https://github.com/bytecodealliance/wasmtime/blob/v51.0.1/docs/stability-wasm-proposals.md) |
| The JavaScript interface | None. Wasmtime has no notion of JavaScript; the `WebAssembly` object is ours to write. | |
| Contributions written with AI tools | Wasmtime's repository tells AI agents never to open pull requests or comment there, and its project's policy requires a human who has read, and answers for, every contribution. | [`AGENTS.md`](https://github.com/bytecodealliance/wasmtime/blob/v51.0.1/AGENTS.md), [Bytecode Alliance AI Tool Use Policy](https://github.com/bytecodealliance/governance/blob/main/AI_TOOL_POLICY.md) |

### 2.4 Adding the two as dependencies

A crate that depends on `boa_engine` 0.22.0 and on `wasmtime` 51.0.1 (features `runtime`, `cranelift`, `pulley`, `wat`, `std`) was built with this tree's pinned toolchain, Rust 1.99.1. It needs 228 packages. Compared with this tree's `Cargo.lock` (1,157 packages) by [`boa-swap/measure/lock_compare.py`](boa-swap/measure/lock_compare.py):

| | Packages |
| --- | --- |
| Already in the tree at the same version | 134 |
| In the tree at a compatible version, which Cargo unifies | 26 |
| Not in the tree | 57 |
| In the tree at an incompatible version, so a second copy | 11: `addr2line`, `gimli`, `mach2`, `num-bigint`, `object`, `r-efi`, `synstructure`, and two each of `wasm-encoder` and `wasmparser` |

`cargo deny check` with this tree's `deny.toml` found every licence on the allowed list, no advisory, and every source allowed. Its check for duplicate versions (`multiple-versions = "deny"`, `deny.toml:96`) failed on the probe alone, which holds two versions of `wasm-encoder`. In the browser that check will need the second copies added to its `skip` list or removed by choosing features. The release build took 80 seconds. A program that only runs JavaScript on Boa came to 12.9 MB with symbols stripped.

### 2.5 The probes

[`boa-swap/probe/`](boa-swap/probe/) is a small program with four parts, built against Boa 0.22.0 and Wasmtime 51.0.1 and run on Linux 7.0 on the machine described in [building.md](../building.md#what-a-build-costs). It is evidence for this plan and not part of the browser.

**`worlds`: Servo-shaped DOM objects in Boa's collector, with two worlds. 16 of 16 checks passed.** The model is in [4.1](#41-wrappers-and-memory) and [4.7](#47-two-worlds-on-one-page). The checks: the same DOM object gives the same wrapper within a world and different wrappers across worlds; properties set on a wrapper or on the global in one world are invisible in the other; replacing methods on prototypes in the page does not reach the other world; a DOM change made in one world is seen in the other; a wrapper that script no longer holds keeps its properties while its DOM object lives; a DOM object out of the tree lives while either world holds its wrapper, and it and both wrappers are freed when neither does; an object held only through a reference to its parent type is still traced as what it is; a reference the collector is not told about keeps its target alive, a leak and not a dangling pointer; a cycle through DOM references and wrapper properties is collected. A reference to a DOM object is 8 bytes, as it is in Servo today.

**`nojit`: no new machine code. 8 of 8 checks passed.** The process first asked the kernel to refuse new executable memory (`prctl(PR_SET_MDWE, PR_MDWE_REFUSE_EXEC_GAIN)`[1]) and confirmed that both ways of obtaining such memory were refused. Then Boa ran a script with closures, a regular expression, a typed array, JSON and a promise job; Wasmtime compiled a module to Pulley bytecode and ran it; JavaScript called a Wasm function that called back into JavaScript; and Wasmtime's compiler to machine code failed with "unable to make memory executable". Without the ban, all of it ran, the machine-code compiler included.

**`bench`: six kernels with no DOM in them.** The same file ran in Boa (a release build) and in servoshell (a debug build; SpiderMonkey itself is downloaded ready-made). Milliseconds, median of three runs; the checksums agreed across all four columns. The first run of this table was made on 9 December 2026 on a machine that was doing other work. It was run again on 10 December 2026 for [`boa-swap/baseline/`](boa-swap/baseline/README.md#the-six-kernels), which says how, and the figures below are from that second run. SpiderMonkey's and Boa's with default features came out within 2 per cent of the first run's totals (940, 109 and 5,857), so the table is confirmed. The column for Boa as [decision record 0003](../decisions/0003-boa-and-wasmtime.md) pins it was added.

| Kernel | Boa 0.22.0, as pinned (`annex-b`, `float16`, `xsum`) | Boa 0.22.0, default features (`float16`, `xsum`, `temporal`) | SpiderMonkey, compilers off (`js_disable_jit`) | SpiderMonkey, defaults |
| --- | --- | --- | --- | --- |
| `fib(27)`, calls | 96 | 100 | 54 | 2 |
| Sieve over a typed array, 2 million | 871 | 868 | 342 | 8 |
| Objects and methods, 300,000 | 968 | 1,020 | 285 | 5 |
| Array `map`, `filter`, `sort`, `reduce`, 200,000 | 446 | 466 | 123 | 10 |
| Strings and a regular expression, 40,000 | 3,089 | 1,695 | 54 | 15 |
| JSON, 20,000 objects 5 times | 1,833 | 1,815 | 76 | 68 |
| **Total** | **7,290** | **5,969** | **937** | **108** |

With default features, as the probe built it, Boa took 6.4 times as long as SpiderMonkey without compilers and 55 times as long as SpiderMonkey with them. As pinned, it took 7.8 and 67 times as long: the strings kernel is 1.8 times slower in the pinned build, for a reason not yet found (the baseline's README gives the four builds that were tried). The gap is uneven. In the first four kernels, which exercise the interpreter, Boa took 1.8 to 3.6 times as long as SpiderMonkey's interpreter. In the last two, which exercise the built-in string, regular expression and JSON code, it took 24 to 31 times as long with default features and 24 to 57 times as long as pinned. Those two are library code, which a compiler for Boa's bytecode would not speed up. These are small kernels on a machine that was doing other work, not websites; the roadmap's open question about real sites, which is [issue #6](https://github.com/Preckster/project-sisu/issues/6), stays open.

**`gcpause`: the length of one collection.** A tree of live objects, one in ten with a JavaScript wrapper, and the time for one full collection that frees nothing:

| Live objects | One full collection |
| --- | --- |
| 10,000 | 0.2 to 0.3 ms |
| 100,000 | 2.6 to 4.0 ms |
| 1,000,000 | 72 to 73 ms |

The pause grows in step with the number of live objects, because every collection visits all of them.

## 3. The approach: one seam, two engines until the switch

**The seam.** Servo's four scripting crates reach SpiderMonkey through one line of the root `Cargo.toml`: `js = { package = "mozjs", … }`. The plan puts a crate of ours on that line instead: `preck/js`, package `preck-js`, library name `js`, so that every `use js::…` in Servo's files still resolves. It has two Cargo features:

- **`spidermonkey`** re-exports `mozjs` whole. Nothing behaves differently. This is the default until milestone 10.
- **`boa`** supplies the same paths and names on top of Boa: first the handful that most files use, then more, in the order the milestones need them.

A file of Servo's that uses only names the `boa` side supplies compiles against either engine without being edited. Files that call the engine's functions directly get a second version for Boa, chosen by the feature. The binding generator gets a second back end. Generated code is not kept in the repository, so both back ends can live side by side at no cost in conflicts.

**Why not remove SpiderMonkey first and port from the bottom up.** That is the shortest route on paper, and three things speak against it.

- *Nothing could be tested end to end for most of the job.* Every DOM object needs the engine, so no page renders, script or not, until wrappers, the generator and nearly all 1,010 files work again. With the seam, each milestone is checked against a build that still passes, and the two builds can be compared test by test: a difference is a fault in our port, not in Servo.
- *Servo keeps arriving.* Decision record 0001 merges Servo once a month, and the first merge is due around 1 January 2027. New Servo code is written against SpiderMonkey's names. If those names keep working on Boa, most of a month's changes to the DOM compile as they are. If every file has been rewritten in another vocabulary, every merge conflicts with it. The seam is therefore worth keeping after SpiderMonkey has gone: it is what lets the fork keep taking Servo's work on the DOM.
- *The other phase 1 work needs pages that run.* The headless mode, the process split and the other swaps are tested on real pages. On `dev` they keep a working engine until Boa is ready.

**What it costs.** Two back ends have to compile for as long as both exist, and the names offered on Boa must behave like SpiderMonkey's closely enough that one source means the same thing under both. That second point is the plan's first open risk ([7](#7-open-risks), R1), and milestone 1 is arranged to test it early, with a test suite that must pass under both features.

**How the stand-in can be faithful.** SpiderMonkey's Rust interface hands out raw pointers and values that the collector does not know about, and asks the caller to "root" them: `rooted!` on the stack, `Heap<T>` inside a struct. Boa's collector needs no registration, but it does need every live reference to be a counted handle. The two fit together if the stand-in makes the rooting types the counted handles: `rooted!` creates a handle and drops it at the end of the scope, `Heap<T>` holds one, and `Handle…` types borrow from them. Code that follows SpiderMonkey's rules is then correct on Boa. Turning a raw pointer back into a handle needs functions that Boa keeps private in 0.22 ([`core/engine/src/object/jsobject.rs:87-104`](https://github.com/boa-dev/boa/blob/v0.22/core/engine/src/object/jsobject.rs#L87-L104)), one more reason the plan carries changes to Boa.

**How Boa and Wasmtime enter the tree** is the first decision of milestone 1 (issue 1 in [section 6](#6-the-first-milestone-as-issues)). This plan's proposal:

- **Boa as a fork that we keep,** pinned by commit, with each change of ours as its own commit on top of a release tag, and offered upstream where the Boa project wants it. Four changes are already known to be needed (objects with their own internal methods, array buffers over foreign memory, an interrupt, collector control), and the roadmap's phase 3 puts a compiler inside Boa. `deny.toml` today allows Git sources only from the `servo` organisation, so the record must also say where the fork lives.
- **Wasmtime from crates.io, unchanged.** Everything this plan needs from it is in its public interface (2.3). Its project does not take pull requests opened by AI agents, and the roadmap says most of this project's code is written by them, so needing a change in Wasmtime would mean a human author or carrying a fork.

## 4. Design notes

### 4.1 Wrappers and memory

**Today.** A DOM object is a Rust struct in a `Box`. It has one wrapper, a JavaScript object that Servo calls its reflector. The wrapper owns the box and frees it when the collector finalises the wrapper (`components/script_bindings/finalize.rs:35`). The struct holds a pointer back to its wrapper (`components/script_bindings/reflector.rs:46-53`). A reference between DOM objects, `Dom<T>`, is a bare pointer (`components/script_bindings/root.rs:153-155`); it is kept valid by telling the collector, in each struct's `JSTraceable`, to keep the target's wrapper alive. References on the stack, `DomRoot<T>`, are entered in a list the collector reads (`root.rs:399-401`). If a struct forgets to trace a `Dom<T>`, the pointer dangles. `crown` exists to catch that at compile time.

**On Boa.** The proposal, which the `worlds` probe exercises in small:

- **DOM objects live in Boa's collector.** The struct is allocated with `boa_gc::Gc`. `Dom<T>` becomes one handle: the same 8 bytes, and the collector follows it by itself.
- **Inheritance stays as it is.** A derived struct still starts with its parent. A handle to the derived type is turned into a handle to the parent with `Gc::cast_unchecked`; the allocation remembers the real type's tracing and freeing functions, so nothing is lost. One rule comes with it: the derived struct must not need stricter alignment than 16 bytes, or the value would sit at a different offset. The generator asserts this at compile time for every interface.
- **Wrappers point at the DOM object; the DOM object holds its wrappers.** A wrapper is a `JsObject` whose Rust data is a `Dom<T>`. The DOM object holds one wrapper per world ([4.7](#47-two-worlds-on-one-page)). The cycle is harmless to a tracing collector (probe check 16). The DOM object is no longer owned by one wrapper, which is what allows more than one.
- **Rooting becomes automatic.** A handle outside the heap is a root. `DomRoot<T>` becomes a clone of the handle, and the root list goes away.
- **A forgotten trace becomes a leak, not a dangling pointer** (probe checks 14 and 15). That is a safer failure. It needs a different guard: a test mode that counts live DOM objects when a page is torn down and fails if any remain. `crown`'s rule against unrooted values stops being a safety check on Boa; whether to keep it as a leak check is decided in milestone 2.
- **`JSTraceable` maps onto Boa's `Trace`.** The derive in `components/jstraceable_derive` (194 lines) writes the impl; Boa's trait has three methods where Servo's has one, and Boa's `custom_trace!` macro produces all three from one body. `#[no_trace]` maps onto `#[unsafe_ignore_trace]`.
- **Layout must not touch handles.** A handle's count is not atomic. Layout reads the DOM from other threads through `LayoutDom<T>`, which is a bare pointer and stays one. Objects never move, so those pointers stay valid. A debug build asserts that handles are cloned and dropped only on the thread that owns the heap.
- **One heap per thread.** Boa's collector is per thread, as each worker has its own SpiderMonkey runtime today. `Trusted<T>`, the reference that may cross threads, keeps its design: a table on the owning thread.
- **Leaving a thread in order.** When a thread ends, Boa frees whatever is left while the thread's other thread-locals are already being destroyed. The probe crashed there until its destructor stopped using one. A script thread must drop its roots and collect before it ends.
- **When the collector runs.** SpiderMonkey is told how much Rust memory hangs off each wrapper (`reflector.rs`, `AddAssociatedMemory`). Boa has no such call, and its threshold cannot be set. Both need a change to Boa; without them a page holding large Rust-side buffers is collected too rarely.

### 4.2 The binding generator

**What stays.** The WebIDL parser and its library (33,083 of the 44,491 lines), `configuration.py`, `Bindings.conf`, and the half of `codegen.py`'s output that does not depend on the engine: the `…Methods` traits, the dictionaries, enums and unions as Rust types, and the lists of interfaces and their parents. This half must come out the same for both engines, so that the 466 implementations in the DOM compile against either.

**What is written anew** is the half SpiderMonkey calls into: the entry points, the tables of properties, the conversions between JavaScript values and Rust types, constructors, the wrap functions, and the handlers for interfaces with indexed or named properties. On Boa an entry point is an ordinary Rust function, `fn(&JsValue, &[JsValue], &mut Context) -> JsResult<JsValue>`, and the 62,181 mentions of `JSJitInfo` have no counterpart, so the output should be far smaller than 840,000 lines. How much smaller is measured in milestone 3.

**The generator stays in Python** for phase 1. It is a build tool and not part of the browser that ships, and the parser it shares with Servo is where upstream fixes arrive. Rewriting it in Rust is possible later and is not needed for the swap.

**Order of work,** by what the 589 files need, each step with its own tests:

| Step | Constructs | Size, from 2.1 |
| --- | --- | --- |
| a | Interfaces, inheritance, constructors, attributes, operations with overloads, constants; numbers, strings, enums and interface types | 619 interfaces, 2,973 attributes, 2,240 signatures, 1,051 constants |
| b | Dictionaries, unions, sequences, records, `any` and `object` | 334 dictionaries, 107 unions |
| c | Callback functions and callback interfaces | 43 and 3; used 746 times |
| d | Promises | used 180 times |
| e | Array buffers and typed arrays | used 173 times |
| f | Indexed and named properties | 32 interfaces |
| g | Global interfaces and namespaces | 8 and 10 |
| h | Iterable, maplike and setlike | 18 declarations |
| i | Members that cannot be redefined (`[LegacyUnforgeable]`: written 10 times in the files, carried by 73 members once the parser has repeated them on descendants) and members other origins may reach (3 interfaces) | with milestone 6e |

**Testing it without a browser.** A set of small WebIDL files, one per construct, with hand-written Rust implementations, generated and run in a bare Boa context with assertions written in JavaScript: property order and attributes, getters and setters, errors for wrong `this` values, overload resolution, conversions. Servo's `TestBinding` interfaces (`components/script/dom/testing/`) are the starting list. The same small files are generated with the SpiderMonkey back end too, so the two can be compared.

### 4.3 The difficult files

| Area | What makes it hard | What Boa offers | Milestone and check |
| --- | --- | --- | --- |
| Typed arrays and buffers | 173 uses in signatures; the Rust side borrows a buffer's bytes while script could detach or resize it; WebGPU hands script an array buffer over memory it does not own (`components/script_webgpu/datablock.rs:98`) | Wrappers for array buffers, typed arrays, data views and shared buffers; detaching with a key. No buffer over foreign memory (2.2) | 6a; `encoding/`, `FileAPI/`, `fetch/api/body/` |
| Promises | The job queue and its checkpoints drive the event loop; rejections must be reported; 180 uses in signatures | `JsPromise`, `JobExecutor`, the rejection tracker hook | 5, then 6b |
| Streams | Volume: 23 files and 14,715 lines written in Rust against promises and rooted values | Nothing stream-specific is needed from the engine | 6b; `streams/` (132 files) |
| Modules | Fetching and linking module graphs, import maps, dynamic `import()`, `import.meta`, JSON and CSS modules | `ModuleLoader`, `SyntheticModule` | 6c; `html/semantics/scripting-1/the-script-element/module/` (304 files), `import-maps/` (96) |
| Structured cloning | [4.4](#44-structured-cloning) | Partial | 6d |
| Window proxies | [4.6](#46-the-boundary-between-realms) | Not possible with the public interface | 6e |

### 4.4 Structured cloning

**Today.** SpiderMonkey serialises (`JS_WriteStructuredClone`, `components/script/dom/bindings/structuredclone.rs:665`) and calls back into Servo for DOM objects. The result is bytes, "Data serialized by SpiderMonkey" (`components/shared/constellation/structured_data/mod.rs:26-28`), plus side tables for blobs, files, points and so on. The bytes travel between threads and processes for `postMessage`, and IndexedDB stores them.

**What Boa 0.22 has.** `boa_wintertc` has a `JsValueStore` and a `structuredClone` built on it. It covers primitives, plain objects, arrays, maps, sets, dates, regular expressions, array buffers (copied or transferred), shared array buffers and typed arrays. Errors are refused ("Errors are not supported yet.", [`core/wintertc/src/store/from.rs:261-262`](https://github.com/boa-dev/boa/blob/v0.22/core/wintertc/src/store/from.rs#L261-L262)). There is no hook for objects of the host. The store can be sent between threads but is a graph in memory, "not serializable as it allows recursive values" ([`core/wintertc/src/store/mod.rs:137-141`](https://github.com/boa-dev/boa/blob/v0.22/core/wintertc/src/store/mod.rs#L137-L141)).

**What we build.** A serialiser of our own in `preck-js`, written against the HTML Standard's algorithm, that:

- writes bytes in a format we define and version, because the data crosses process boundaries and IndexedDB keeps it on disk;
- calls out for the 15 serialisable and 6 transferable interfaces, through the traits Servo already has (`components/script/dom/bindings/serializable.rs` and `transferable.rs`);
- covers errors and the remaining built-in types.

`JsValueStore` is a useful reference for walking Boa's built-in types. Data that an earlier build stored through SpiderMonkey cannot be read back; before a public release nothing depends on that, and the format's version number is what makes later changes safe.

### 4.5 WebAssembly through Wasmtime

**The `WebAssembly` object is ours to write.** `Module`, `Instance`, `Memory`, `Table`, `Global`, `Tag` and `Exception`, `compile`, `instantiate` and their streaming forms, as interfaces implemented in Rust over Wasmtime, following the WebAssembly JavaScript Interface[2]. They are written as WebIDL like any other interface and go through the generator. Servo's hook for the content security policy (`is_wasm_evaluation_allowed`, `components/script/dom/security/csp.rs:123`) is called from our code where SpiderMonkey calls it today.

**Calls in both directions** work with plain Wasmtime and plain Boa: the `nojit` probe calls a Wasm export from JavaScript, and that export calls an import implemented by a JavaScript function. The awkward part is Rust's thread rules. A host function given to Wasmtime must be `Send + Sync`, and nothing of Boa's is. The probe keeps the JavaScript side in the store's own data and reaches the running context through a pointer set for the duration of the call. The real bridge needs the same arrangement, made safe in one place.

**Shared memory.** The standard requires `Memory.buffer` to be an `ArrayBuffer` over the very bytes Wasm uses, not a copy[2]. Boa's array buffers own their bytes (2.2). Two ways out, to be chosen at the start of milestone 8:

1. Change Boa so that an array buffer can sit on memory it does not own, with the host answering for its lifetime and for detaching it when the memory grows. WebGPU needs the same thing.
2. Have Wasmtime use memory that we allocate (`MemoryCreator`). This does not remove the need for (1), because Boa must still be handed bytes it did not allocate.

So (1) is required, and (2) is a choice about who allocates.

**Shared objects.** A JavaScript value passed into Wasm as an `externref` cannot go inside Wasmtime's `ExternRef`, which wants `Send + Sync`. The bridge keeps a table of JavaScript values on the Boa side and gives Wasm an index into it; the entry is released when Wasmtime's collector drops the reference. A cycle that runs through both collectors, a JavaScript object holding a Wasm object that holds the JavaScript object, is not collected by either. That is a known limit of joining two collectors and is recorded as risk R7.

**Threads.** Wasm threads need a memory shared between workers and a `SharedArrayBuffer` over it. Pulley does not support the threads proposal (2.3). While content processes may not create machine code, Wasm threads are therefore not available. That is a limit of phase 1 and is stated as such.

### 4.6 The boundary between realms

**What needs a boundary.** Script in one window can hold a reference to another window: a frame, an opener, a pop-up. If the other window is of another origin, only a fixed short list of properties may be reached. The object script holds is not the `Window` itself but a `WindowProxy`, which also keeps pointing at the right `Window` as the frame navigates. `Location` has the same cross-origin rule. In this tree the rule covers 3 interfaces and 30 members.

**Why proxies alone do not do it.** The roadmap expects to build the boundary from proxies, and Boa lets Rust code supply a proxy's traps. But a JavaScript proxy is held to the language's invariants against its target object; one of them is that "a property cannot be reported as non-configurable, unless it exists as a non-configurable own property of the target object"[3]. The HTML Standard defines `WindowProxy`'s behaviour as "a willful violation of the JavaScript specification's invariants of the essential internal methods to maintain compatibility with existing web content"[4]. A proxy cannot follow that definition. Nor can a proxy's target be changed when a frame navigates. The 32 interfaces with indexed or named properties have a milder form of the same problem, and a cost one: with a proxy, every property read on an `HTMLCollection` or a `NodeList` goes through a trap call.

**What is needed.** The way SpiderMonkey and the standards do it: objects whose internal methods (get, set, define, delete, enumerate and so on) are Rust functions. Boa has exactly this inside, for its own arrays, strings and proxies, and does not let an embedder use it (2.2). Opening it is a small change to Boa in lines and a large one in what it permits. With it:

- the 32 interfaces get internal methods written by the generator (step f in 4.2);
- `WindowProxy` and `Location` get theirs by hand, following the HTML Standard's algorithms step by step, which is what `windowproxy.rs` does today in SpiderMonkey's terms;
- each window is its own realm, with its own global object and prototypes; Boa's hook for a separate global `this` lets the `WindowProxy` be what script sees as `window`.

SpiderMonkey also puts a membrane between compartments, so that an object of one never appears raw in another. Boa has no compartments. Same-origin windows may touch each other's objects directly, which is correct, and different-origin windows meet only at `WindowProxy` and `Location`, which hand out nothing but primitives, functions made for the caller's realm, and other `WindowProxy` objects. The boundary therefore rests on those two objects being right, and the web platform tests for them are the check (`html/browsers/origin/cross-origin-objects/`, `html/browsers/the-window-object/`). Until site isolation, the process boundary does not help here: frames of different origins share a process.

### 4.7 Two worlds on one page

An extension's content script must see the page's DOM but not the page's JavaScript: not its globals, not its changed prototypes, not the properties it put on DOM objects, and the page must not see the script's. The roadmap asks for this to be designed in during phase 1. Servo today has no such thing; its user scripts run in the page's own global (`components/script/dom/userscripts.rs`).

**The design,** which the `worlds` probe runs:

- **A world is a realm.** The page's world is the window's realm. Another world is a second realm in the same context, on the same thread and heap, with its own global object and its own copies of every prototype.
- **A DOM object has one wrapper per world.** It holds them in a small table, with the page's world first so that the common case costs one load. The wrap function looks up the world of the current realm, kept in the realm's host data.
- **Wrappers never cross.** A wrapper made for one world is never handed to another; a value that must cross, a message for example, is cloned.
- **Lifetime.** A DOM object lives as long as any world's wrapper is reachable or the DOM holds it, and all its wrappers live as long as it does. Properties a content script puts on a wrapper are therefore still there when it next looks the node up (probe check 7).

Everything else an extension needs is phase 4. What phase 1 must get right is the table, because adding a second wrapper later to a design where the wrapper owns the object would mean redoing 4.1. Milestone 2 builds the table; milestone 9 runs a script in a second world on a real page.

### 4.8 No new machine code

The roadmap wants content processes to forbid the creation of machine code for as long as there is no compiler in them. On Windows that is the process mitigation policy `ProhibitDynamicCode`[5]; on Linux, `PR_SET_MDWE`[1]. What the plan does with it:

- **JavaScript.** Boa is an interpreter, and so is its regular expression engine. The `nojit` probe ran both under the ban.
- **WebAssembly.** In content processes Wasmtime runs on Pulley. The module is still translated by Cranelift, which runs as ordinary code and produces bytecode; the probe did this under the ban too. Pulley costs roughly a factor of ten against compiled code by Wasmtime's own account (2.3), and it rules out Wasm threads (4.5).
- **A rule from milestone 1 onwards:** nothing that runs in a content process may map executable memory. The probe becomes a test (issue 7 in section 6), and from milestone 4 the same test runs the content process's own start-up and a page load under the ban.
- **For phase 3.** A compiler for Boa, and Cranelift's machine code for Wasm, would both break the ban. The roadmap already says the compiler may need its own process. Nothing in phase 1 should assume code can be made in the process that runs the page.

The Windows half of the test needs a Windows build, which is [issue #16](https://github.com/Preckster/project-sisu/issues/16). The same code paths are covered on Linux until then.

### 4.9 Testing during the swap

Pages cannot run on Boa until milestone 5, so progress is checked in layers, each available earlier than the next.

| Layer | What it checks | From |
| --- | --- | --- |
| The default build | That nothing we changed broke the browser: the build, `./mach test-unit`, and the web platform tests against the SpiderMonkey baseline | Milestone 1, always |
| Both-engines tests | One test suite for `preck-js`, run under each feature: the same assertions about handles, rooting, values and conversions | Milestone 1 |
| Test262 | That our Boa, with our changes, still passes what Boa 0.22.0 passes (51,225 tests) and with which features | Milestone 1 |
| Collector tests | The probe's 16 checks as unit tests, a mode that collects at every allocation, and a count of live DOM objects at teardown | Milestone 2 |
| Generator tests | The small WebIDL files of 4.2, on both back ends | Milestone 3 |
| The stub count | The number of places in the Boa build marked "not yet ported"; it only falls | Milestone 4 |
| Pictures | Pages without script: the build-check page of [building.md](../building.md) and the reference tests that contain no script, compared with the SpiderMonkey build | Milestone 4 |
| Web platform tests, engine against engine | Every directory, as the share of the subtests the SpiderMonkey build passes that the Boa build passes too | Milestone 5 |
| No new machine code | The content process under the ban | Milestone 1 as a probe, milestone 4 for a page |
| Speed and memory | The six kernels, the collection pause, memory per DOM node, against the recorded figures | Milestone 1, re-run at 5 and 10 |

**The baseline** is recorded once in milestone 1 and again after each monthly merge: the web platform test results of the default build with SpiderMonkey's compilers on and with `js_disable_jit`. The second is the fair comparison for an interpreter and the configuration the sandbox would force. Servo's expected results in `tests/wpt/meta` (20,777 files) describe SpiderMonkey's Servo. The Boa build is not judged against them but against the recorded baseline, so that a test Servo already fails does not count against the port. The first recording, made on 9 and 10 December 2026 at `e61b8e4`, is in [`boa-swap/baseline/`](boa-swap/baseline/README.md): 63,968 tests, 40,920 passed completely with SpiderMonkey's compilers on and 40,475 with them off. The two differ almost only in `wasm`, because without its compilers SpiderMonkey runs no WebAssembly.

**Where the tests run.** Building is not yet part of the automated checks; that is issue #16. Until it is, the checks in this plan are run by whoever does the work, with the commands the milestone names, and their output goes into the pull request.

## 5. Milestones

Each milestone ends with a check that can be run. Numbers called *proposed* are this plan's suggestion and can be changed when the milestone's issues are filed.

### Milestone 1: the ground, with SpiderMonkey still doing everything

**Goal.** Decide how Boa and Wasmtime enter the tree, put the seam in place without changing behaviour, record what "working" means in numbers, and test the claim that one source can serve both engines.

**Work.** The nine issues of [section 6](#6-the-first-milestone-as-issues).

**Check.** With the default features: `./mach build` passes, the build-check page of building.md renders the same picture as before the milestone, and `./mach test-unit` passes. `cargo deny --locked --all-features check` passes. The baseline files are in the repository. The both-engines test suite passes under `spidermonkey` and under `boa`. The no-new-machine-code test passes.

### Milestone 2: wrappers and memory on Boa

**Goal.** The memory model of 4.1 in `preck-js` and `script_bindings`, complete enough for the generator to target.

**Work.** `Dom`, `DomRoot`, `MutNullableDom`, `Reflector` and `Heap` on Boa; the `JSTraceable` derive and `#[dom_struct]` writing Boa's `Trace`; the table of wrappers per world; weak references; `Trusted`; orderly shutdown of a thread; the changes to Boa for collector control; the live-object count.

**Check.** The probe's 16 checks, and checks of what phase 0's trial covered (inheritance, wrapper identity, events, collection, jobs, realms and proxies), pass as unit tests, and pass again in the mode that collects at every allocation. `Dom<T>` and `Option<Dom<T>>` are 8 bytes (asserted, as `tests/unit/script/size_of.rs` does for today's types). A tree of 100,000 and of 1,000,000 real `Node` structs is built and collected, and the pause and the bytes per node are recorded beside the probe's figures. No DOM object is alive after teardown.

**Depends on.** Milestone 1.

**Issues.** The work is broken into 18 issues in [`boa-swap/milestone-2.md`](boa-swap/milestone-2.md), which also says where this section does not hold as written.

### Milestone 3: the generator writes Boa glue

**Goal.** A second back end for `codegen.py`, as in 4.2.

**Work.** Steps a to h of 4.2, each an issue or a few. Step i waits for 6e.

**Check.** All 589 WebIDL files generate with both back ends in one build. `cargo check -p servo-script-bindings --features boa` passes. The engine-independent half of the output is identical between the back ends (a diff of the trait definitions is empty). The generator tests of 4.2 pass on both back ends. The size of the Boa output is recorded.

**Depends on.** Milestone 2.

### Milestone 4: the scripting crates build on Boa, and pages without script render

**Goal.** `./mach build --features boa` produces a servoshell that loads, lays out and paints a page that contains no script. That build is the default one with the engine swapped: every web feature, no `js_jit` ([`boa-swap/milestone-4.md`](boa-swap/milestone-4.md), D1).

**Work.** The features `spidermonkey` and `boa` on every crate from the scripting crates up to `servoshell`, and `mach`'s handling of `--features boa`. Whatever the 998 files that import no function of the engine's API still need from the stand-in. For the 53 that do (49 that import one, 4 that call one by path; counted on 18 December 2026), a Boa version that compiles, with each unported path marked by one macro that panics with the file and line. Creating the engine, a realm and a global for a window, which run on every page, with or without script: the runtime and its job queue, the realm with its interface objects, the `WindowProxy`, and a wrapper for every node. `script_bindings` with every web feature. The JavaScript debugger switched off on Boa.

**Check.** The build passes. The build-check page of building.md with its `<script>` element removed renders the same picture, byte for byte, on both builds. The reference tests that contain no script (the baseline's list, without its one `reftest-wait` test) give the same results on both builds, run with `./mach test-wpt --legacy` because the default executor runs script; differences are listed and explained. The count of "not yet ported" marks is recorded as the starting figure. A page load passes under the no-new-machine-code ban, in a content process (`--multiprocess --sandbox`). The real `Node` is measured and `size_of.rs` asserts the Boa sizes; the generated glue of the real interfaces runs in tests; the figures of milestone 3's check are repeated for `script`.

**Depends on.** Milestone 3.

**Issues.** The work is broken into 19 issues in [`boa-swap/milestone-4.md`](boa-swap/milestone-4.md), which also says where this section did not hold as written and has the first measurement: 284 errors in 78 files on 18 December 2026.

### Milestone 5: scripts run

**Goal.** Classic scripts, event handlers and callbacks, timers, promise jobs and their checkpoints, error reporting, the console, and the script execution that WebDriver needs.

**Check.** The build-check page with its script shows "The script ran: 6 x 7 = 42". `./mach test-wpt` runs against the Boa build and reports. In `dom/`, `html/dom/`, `html/webappapis/timers/` and `console/`, the Boa build passes at least 90% (*proposed*) of the subtests the baseline passes, and crashes on none. The kernels and the collection pause are measured again on this build.

*Added by milestone 4's check ([`boa-swap/milestone-4-check.md`](boa-swap/milestone-4-check.md), section 6):* the reference tests without script (milestone 4's list) give the same results on both builds, among them the 54 in which a frame of another script thread reaches the `6e` stub of `WindowProxy::new_dissimilar_origin`; and `window`, `self`, `location` and `top` are defined on a window's global.

**Depends on.** Milestone 4.

**Issues.** The work is broken into 16 issues in [`boa-swap/milestone-5.md`](boa-swap/milestone-5.md), which also says in five places where this section does not hold as written: a stub of a later milestone that script reaches must throw, the `.worker` variants of the four directories are left out of the 90 % (they must still not crash), the same-origin half of the `WindowProxy` comes forward from 6e, the realm of a function is needed already here, and the percentage is of subtests compared by name between two builds of one commit.

**Milestones 6 to 10** are broken into issues in [`boa-swap/milestone-6.md`](boa-swap/milestone-6.md). Its section 7 has where this section does not hold as written, and the lines below that begin with *Changed* follow it. How far the Boa build is from the gate, in numbers, is in [`boa-swap/distance.md`](boa-swap/distance.md).

### Milestone 6: the difficult files

Five parts. They depend on milestone 5 and not on each other, so they can be worked side by side. For each, the check is the named directories of the web platform tests at 90% (*proposed*) of the baseline, and no "not yet ported" mark left in the named files.

| Part | Work | Directories |
| --- | --- | --- |
| 6a | Typed arrays and buffers: `buffer_source.rs` and the 45 other files that use it; the change to Boa for buffers over foreign memory | `encoding/`, `FileAPI/`, `fetch/api/body/` |
| 6b | Promises in full, and streams | `streams/`, `fetch/api/response/` |
| 6c | Modules, dynamic import, import maps, JSON and CSS modules | `html/semantics/scripting-1/the-script-element/module/`, `import-maps/` |
| 6d | Structured cloning as in 4.4, messaging, and IndexedDB's values | `html/infrastructure/safe-passing-of-structured-data/`, `html/webappapis/structured-clone/`, `webmessaging/`, `IndexedDB/` |
| 6e | The change to Boa for internal methods; indexed and named properties on it (generator step f, revisited); `WindowProxy`, `Location`, named properties of `Window`; generator step i | `html/browsers/the-window-object/`, `html/browsers/origin/cross-origin-objects/`, `html/browsers/windows/` |

### Milestone 7: workers, worklets, and stopping script

**Goal.** An engine per worker thread; messages and shared buffers between them; `terminate()`; stopping a script that will not stop.

**Work.** One Boa context and heap per worker. `SharedArrayBuffer` and `Atomics` across threads. The change to Boa for an interrupt: Servo asks SpiderMonkey to interrupt running script today (`components/script/event_loop/script_thread.rs:455` and `:890`), and Boa has only fixed limits.

**Check.** `workers/` at 90% (*proposed*) of the baseline. A worker in an endless loop is gone within a second of `terminate()`. A page in an endless loop can be closed.

*Changed on 26 December 2026:* `SharedArrayBuffer` and `Atomics` between threads are not part of the milestone. Pages do not have them on SpiderMonkey's build either.

**Depends on.** Milestones 5 and 6d.

### Milestone 8: WebAssembly through Wasmtime

**Goal.** The `WebAssembly` object of 4.5, on Pulley.

**Check.** `wasm/jsapi/` (153 files) and `wasm/webapi/` (94 files) at 90% (*proposed*) of the baseline, leaving out tests that need Wasm threads, which are listed. The whole run passes under the no-new-machine-code ban. `Memory.buffer` shares its bytes with the instance, shown by a test that writes on one side and reads on the other.

*Changed on 26 December 2026:* the baseline for `wasm/` is SpiderMonkey's default build. With `js_disable_jit` it runs no WebAssembly.

**Depends on.** Milestones 5 and 6a.

### Milestone 9: a script in a second world

**Goal.** Use the table from milestone 2 on a real page: a way, for tests and later for extensions, to run a script in a world of its own.

**Check.** The probe's world checks, rewritten as tests on a real page with real DOM interfaces, pass: separate globals and prototypes, a shared DOM, wrapper identity per world, properties that survive collection, nothing leaked at teardown. User scripts can be run in a world of their own.

**Depends on.** Milestones 5 and 6e.

### Milestone 10: the switch, then the removal

**Goal.** Boa becomes the default. SpiderMonkey leaves the tree.

**The gate, all *proposed*.**

- Web platform tests: in every directory the baseline covers, the Boa build passes at least 95% of the subtests the `js_disable_jit` baseline passes, or the shortfall is listed and accepted by name.
- No test crashes that does not crash on the baseline.
- The roadmap's phase 1 gate holds on the Boa build: real pages load, scroll and navigate. A first slice of the target sites in `docs/measurements/compatibility-target-sites.csv` is loaded on both builds and the differences are recorded.
- The kernels' total is no worse than 3 times the `js_disable_jit` figure (6.2 times when this was written, 1.8 on 26 December 2026: [`boa-swap/distance.md`](boa-swap/distance.md), section 3).
- The content process starts and loads pages under the no-new-machine-code ban.
- No "not yet ported" mark remains.

*Changed on 26 December 2026* ([`boa-swap/milestone-6.md`](boa-swap/milestone-6.md), section 7):

- `wasm/` is held against SpiderMonkey's default build.
- *Changed on 27 December 2026:* the 95% for `wasm/` counts `wasm/jsapi/`, `wasm/webapi/` and `wasm/serialization/`. What is switched off (the garbage collection proposal, JavaScript promise integration, the legacy instructions for exceptions) is named with its number ([`boa-swap/milestone-8.md`](boa-swap/milestone-8.md), section 9). `wasm/core/` is not left out silently: with a harness that needs neither garbage collection nor `memory64` it must show that the features that are on are right ([#2092](https://github.com/preck-dev/project-sisu/issues/2092), which also says whether that, `memory64` and the JavaScript string built-ins must come before the switch).
- A directory in which the baseline passes fewer than 100 subtests may fall short by up to five, each named.
- Beside the kernels there is a line for pages: a first visit to the heavy sites of [`boa-speed.md`](boa-speed.md) takes no more than 1.5 times SpiderMonkey without compilers.

**Then, in separate pull requests:** the default feature becomes `boa`; after one monthly merge has been taken on the new default, the `spidermonkey` feature, the `mozjs` dependency, the SpiderMonkey back end of the generator and the SpiderMonkey versions of the split files are deleted. Servo's JavaScript debugger for its developer tools (`components/script/dom/debugger/`, driven by `components/default-resources/resources/debugger.js`) is built on SpiderMonkey's debugger interface, which Boa lacks; it is switched off on Boa from milestone 4 and removed here. The roadmap has not yet placed developer tools in a phase.

**Check.** `cargo tree -i mozjs` and `cargo tree -i mozjs_sys` find nothing. The build downloads no SpiderMonkey. The gate's results are in the pull request.

**Depends on.** Milestones 6, 7 and 8. *Changed on 26 December 2026:* milestone 9 comes after the switch, because nothing in the gate needs it.

## 6. The first milestone as issues

Nine issues, written to be filed as they are. "Depends on" names issues of this list by number.

### Issue 1: Decision record 0003: how Boa and Wasmtime enter the tree

**Goal.** Decide, in `docs/decisions/0003-boa-and-wasmtime.md` (or the next free number), how the two engines are depended on, so that every later issue pins the same thing.

**Acceptance criteria.**

- [ ] The record states, for Boa and for Wasmtime: the version or commit pinned; whether it comes from crates.io, from a fork, or as a copy in the tree; and who may move the pin and how.
- [ ] For Boa it states where our changes live, how each is kept apart from upstream's code, and what is offered upstream. It names the four changes this plan already needs (internal methods for host objects, array buffers over foreign memory, an interrupt, collector control) and the private functions the stand-in needs.
- [ ] It records what Boa's and Wasmtime's projects say about contributions written with AI tools, with links, and what follows for us.
- [ ] It states the Cargo features switched on for each, including Boa's `annex-b` and its `intl` choice, with the reason.
- [ ] It says what changes in `deny.toml` (sources, and the `skip` list for the 11 second copies in 2.4 of the plan) and shows `cargo deny --locked --all-features check` passing with those changes on a scratch branch.
- [ ] Anything only the owner can do (creating a repository, a public statement to another project) is listed as a question for the owner, not assumed.

**Depends on.** Nothing.

### Issue 2: Add `preck-js`, the seam, with SpiderMonkey passed through unchanged

**Goal.** Put our crate between Servo's scripting crates and `mozjs` without changing what the browser does.

**Acceptance criteria.**

- [ ] A crate `preck/js` (package `preck-js`, library name `js`) exists with a feature `spidermonkey`, on by default, under which it re-exports `mozjs` whole, macros included, and forwards every feature this tree asks of `js`: `intl` and `libz-sys` from the root `Cargo.toml`, and `crown`, `debugmozjs`, `jit`, `jitspew` and `profilemozjs` from `components/script/Cargo.toml`.
- [ ] The `js` entry of the root `Cargo.toml` points at it. No file under `components/` or `ports/` changes except Cargo manifests.
- [ ] `./mach build` passes. The build-check page of `docs/building.md` (step 8) renders a picture identical, byte for byte, to the one from the commit before.
- [ ] `./mach test-unit` passes. `./mach build --use-crown` passes, which shows that the plug-in still finds SpiderMonkey's types through the re-export.
- [ ] `./mach test-tidy --no-progress --all` and `cargo deny --locked --all-features check` pass.

**Depends on.** Nothing. (The workspace line `"preck/*"` comes with whichever crate under `preck/` lands first.)

### Issue 3: Add Boa and Wasmtime behind the `boa` feature

**Goal.** Make the two engines buildable in the workspace, used by nothing yet.

**Acceptance criteria.**

- [ ] `preck-js` has a feature `boa`, off by default, that depends on Boa and Wasmtime exactly as decision record 0003 says.
- [ ] `cargo build -p preck-js --no-default-features --features boa` passes with the pinned toolchain.
- [ ] The default build is unchanged: `cargo tree -p servoshell` lists neither Boa nor Wasmtime.
- [ ] `cargo deny --locked --all-features check` passes; every entry added to `deny.toml` has a comment saying which crate brings the duplicate.
- [ ] The pull request states the number of packages added to `Cargo.lock` and the time `cargo build -p preck-js --features boa` takes from clean.

**Depends on.** 1, 2.

### Issue 4: Record the SpiderMonkey baselines

**Goal.** Write down what the default build does today, so that every later milestone has something to be compared with.

**Acceptance criteria.**

- [ ] The web platform tests are run on the default build twice, with default preferences and with `--pref js_disable_jit=true`, at a named commit.
- [ ] For each run, the repository holds a file with, per top-level test directory, the number of tests and subtests and how many passed, and the raw log is attached to the pull request or its location is given.
- [ ] A list of the reference tests that contain no script (no `<script>` element, no event handler attributes, no `javascript:` URL) is in the repository, with the command that made it.
- [ ] The six kernels of `docs/design/boa-swap/probe/bench/` are run on both configurations and on Boa at the pin of decision record 0003, three runs each, and the table of 2.5 in the plan is updated or confirmed.
- [ ] The time a full run takes, and on what machine, is stated.
- [ ] The pull request says how to repeat each run.

**Depends on.** Nothing for SpiderMonkey's figures; 1 for Boa's.

### Issue 5: Run Test262 against our Boa and record the result

**Goal.** Know what our pinned Boa passes, with our features, before we change it.

**Acceptance criteria.**

- [ ] Test262 is run with Boa's own tester against the pin of decision record 0003, at the Test262 commit Boa's `test262_config.toml` names, with the features the record switches on.
- [ ] The totals (tests, passed, ignored, failed, panics) are in the repository and are compared with Boa's published figures for the same version (for 0.22.0: 53,578, 51,225, 1,781, 572 and 0); any difference is explained.
- [ ] The run is repeated with `annex-b` on and off, and the difference is stated.
- [ ] The pull request gives the command and the time it takes, so that the run can be repeated after every change to our Boa.

**Depends on.** 1.

### Issue 6: The first slice of the stand-in on Boa, with one test suite for both engines

**Goal.** Test the plan's central claim: that code written against SpiderMonkey's names can mean the same thing on Boa.

**Acceptance criteria.**

- [ ] Under the feature `boa`, `preck-js` offers, at the same paths as `mozjs`: `context::JSContext` and `NoGC`, `realm::CurrentRealm` and `AutoRealm`, `jsapi::JSObject` and `Heap`, `rust::HandleObject`, `HandleValue`, `MutableHandleObject` and `MutableHandleValue`, `jsval::JSVal` with `UndefinedValue`, `NullValue` and `ObjectValue`, the macro `rooted!`, and the traits `conversions::ToJSValConvertible` and `FromJSValConvertible` for numbers, booleans and strings.
- [ ] A test crate uses only those names. It is built and run twice, once with each feature, from the same source. It covers at least: making an object and reading and writing a property through handles; a value in `Heap` inside a traced struct surviving a collection; a `rooted!` value surviving a collection and being freed after its scope; converting numbers, booleans and strings both ways; entering a second realm and leaving it.
- [ ] Every test passes under both features.
- [ ] The pull request lists each place where SpiderMonkey's behaviour could not be matched exactly, and what the stand-in does there.
- [ ] No file of Servo's changes.

**Depends on.** 3.

### Issue 7: Keep the no-new-machine-code probe as a test

**Goal.** Make "nothing in a content process maps executable memory" a check that fails when it stops being true.

**Acceptance criteria.**

- [ ] A Linux-only integration test in `preck-js` under the feature `boa` does what `docs/design/boa-swap/probe/src/bin/nojit.rs` does: applies `PR_SET_MDWE`, confirms the ban, runs JavaScript on Boa, runs a Wasm module on Pulley, makes a call from JavaScript into Wasm and back, and confirms that compiling Wasm to machine code is refused.
- [ ] The test runs in a child process, so that the ban does not reach the test runner.
- [ ] It is skipped, with a message, on a kernel older than 6.3, and on other systems.
- [ ] `cargo test -p preck-js --no-default-features --features boa` passes.

**Depends on.** 3.

### Issue 8: A check that stops direct engine use from spreading

**Goal.** Keep the 49 files that call the engine directly from becoming more without anyone noticing, including through the monthly merges.

**Acceptance criteria.**

- [ ] A script in the repository lists the Rust files of the four scripting crates that import from `js::rust::wrappers2`, `js::rust::wrappers` or `js::glue`, and compares the list with one kept in the repository.
- [ ] It fails, naming the file, when a file not on the list appears, and when a listed file no longer needs to be.
- [ ] It also prints the figures of 2.1 in the plan (files importing from `js`, distinct items, the share of the 8 most imported), so that they can be followed over time.
- [ ] `./mach test-tidy` or the `Style` check runs it; `docs/checks.md` says so.
- [ ] The list at the commit of the pull request has 49 entries, or the pull request explains the difference.

**Depends on.** 2.

### Issue 9: Measure what the first monthly merge costs the scripting layer

**Goal.** Find out, on the first real merge of Servo (the bump to 0.10.0, expected around 1 January 2027), how much of a month of Servo touches what this plan replaces.

**Acceptance criteria.**

- [ ] For that merge, a short report added to `docs/design/boa-swap.md` gives: the files changed in the four scripting crates; how many of them are on the list of issue 8; the new items imported from `js`, and how many the stand-in does not yet offer; the lines changed in `codegen.py`, `configuration.py` and `Bindings.conf`; and the WebIDL files added or changed.
- [ ] It states whether the default build and the both-engines tests passed after the merge without changes to `preck-js`, and if not, what had to change.
- [ ] It gives a figure this plan can use for risk R8 and for the fourth observation of section 8: the number of files in the scripting crates that needed work by hand.

**Depends on.** 2, 6, 8, and the merge itself.

## 7. Open risks

| # | Risk | What would resolve it |
| --- | --- | --- |
| R1 | **One source for two engines may not hold.** SpiderMonkey's values can be copied freely and Boa's handles are counted; lifetimes and `unsafe` contracts differ. If the stand-in cannot match closely enough, files have to be edited after all, and merges get dearer. | Issue 6 gives the first answer on the 8 commonest names. Milestone 4 gives the full one: the number of files that import no function of the engine's API and still needed editing to build on Boa. |
| R2 | **Boa may not take our changes,** or may take them in another shape. Four are needed for certain. We have not asked. Boa's contribution guide at 0.22 says nothing about AI-written code. | Decision record 0003. Then asking the Boa project, which is a public statement and so a matter for the owner. A fork works without upstream's consent; the cost is carrying it. |
| R3 | **Collector pauses.** Every collection visits the whole heap with script stopped: about 72 ms for a million live objects in the probe, and 298 ms in the browser for a million `div` elements made by script, where SpiderMonkey takes 182 ms ([`milestone-5-kernels.md`](boa-swap/milestone-5-kernels.md)). The threshold cannot be tuned in 0.22. Boa's own plans for its collector were not looked into. | Measure on real pages at milestone 5. If pauses on the target sites pass 50 ms: tune the threshold (needs the collector change), then consider collecting in steps, in the fork or upstream. |
| R4 | **Speed.** 6 to 8 times SpiderMonkey's interpreter on small kernels, and 24 to 57 times on strings and JSON (2.5; the high end is the build of Boa that decision record 0003 pins). | Issue 4 repeats the measurement. From milestone 5, profile page loads of the target sites and fix the library hot spots first; they are ordinary Rust. This is the roadmap's open question and [issue #6](https://github.com/Preckster/project-sisu/issues/6), and it stays open until then. |
| R5 | **`WindowProxy` and the cross-origin rule** depend on a change to Boa that opens its internal methods, and the boundary then rests on two hand-written objects with no second line of defence inside a process. | Do 6e's change to Boa first and run `html/browsers/origin/cross-origin-objects/` before the rest of 6e. The independent security audit the roadmap asks for should read this code in particular. |
| R6 | **Wasm memory** needs array buffers over memory Boa does not own, with correct detaching when memory grows. **Wasm threads** are not possible on Pulley. | A design note and a test at the start of milestone 8. Threads: accepted as a phase 1 limit; reopened with the phase 3 compiler. |
| R7 | **Two collectors.** A cycle through Boa's heap and Wasmtime's is never freed. | Measure whether real pages make such cycles (milestone 8). If they do, the answer is a cycle check across the bridge, which is known to be hard. |
| R8 | **Monthly merges while the swap runs.** Servo's scripting code changes every month; the generator changes too, and each change to its SpiderMonkey half has to be repeated in the Boa half. | Issue 9 measured the first merge, one week of Servo: **2 files** of the scripting crates needed work by hand, and nothing had to be repeated in the Boa half of the generator ([section 10](#10-the-first-monthly-merge-measured-issue-9)). Issue 8 catches new direct engine use at once. |
| R9 | **The amount of generated code.** 840,000 lines today; compile time and binary size on Boa are unknown. | Measured in milestone 3. |
| R10 | **Layout and handles.** A handle cloned or dropped on a layout thread corrupts a count silently. | The debug assertion of 4.1, and running the reference tests of milestone 4 with it on. |
| R11 | **The structured clone format** is ours to design and is written to disk by IndexedDB. | A version number from the first day (4.4), and a test that reads data written by the previous format version. |
| R12 | **Language features the web uses that Boa leaves out or has off by default:** the legacy `RegExp` properties, `Intl` parts, Annex B. SpiderMonkey is built with `intl` here. | Issue 5 records what passes with which features. Milestone 10's site comparison shows what real pages miss. |
| R13 | **Developer tools lose their JavaScript debugger,** which is built on SpiderMonkey's. | Accepted for phase 1; the roadmap has not placed developer tools. Reopened when it does. |
| R14 | **Boa's pace and people.** Releases so far: 0.20 in December 2024, 0.21 in October 2025, 0.21.1 in March 2026, 0.22 in August 2026. The project's health was not otherwise assessed. | Decision record 0003 should say how we would carry Boa alone if we had to. |
| R15 | **The proposed numbers** in the milestone checks (90%, 95%, 3 times) are judgement, not measurement. | Set them again when issue 4 has produced the baseline. |

## 8. Fallback: what would mean a wall

The roadmap's fallback is to stop porting Servo's scripting layer and assemble an engine from Servo's reusable components instead. That would mean writing a DOM of our own for Boa and keeping Servo's style system, layout, networking and rendering.

**Two kinds of wall, and the fallback helps with only one.** If the trouble is in *moving Servo's 340,000 lines of scripting code onto Boa*, the fallback removes the trouble. If the trouble is in *Boa itself*, its speed, its collector, its correctness, a DOM of our own would sit on the same engine and inherit it. The observations below say which kind each is.

**The seam changes what a wall costs.** Until milestone 10, `dev` runs on SpiderMonkey. If the swap stalls, the browser still works, the rest of phase 1 continues, and the all-Rust goal is late, not lost. That also means the decision to fall back never has to be rushed.

Each observation names the milestone at which it can first be made. Where it needs a measure of effort it uses the monthly merge as its clock, since the roadmap sets no dates.

| # | Observation | First visible | Kind | What it would mean |
| --- | --- | --- | --- | --- |
| 1 | **The memory model cannot be made sound on Boa's collector.** Milestone 2's checks, the collect-at-every-allocation mode and the teardown count, cannot all pass without replacing the collector, not just adjusting it. | Milestone 2 | Boa | The fallback does not help; a DOM of our own would need the same collector. The question becomes whether we write a collector for Boa. |
| 2 | **The stand-in does not carry the bulk.** At milestone 4, more than 30% (*proposed*) of the 998 files that import no function of the engine's API (961 when this was written) had to be edited to build on Boa. At the start of milestone 4, 38 of them failed to build (3.8%, [`boa-swap/milestone-4.md`](boa-swap/milestone-4.md), section 4.4). Milestone 4 edited 55 of the 998 (5.5%), so the wall was not reached ([`boa-swap/milestone-4-check.md`](boa-swap/milestone-4-check.md), section 4). | Milestone 4 | The port | The premise of section 3 is false: the layer is not shallow in practice, every merge will conflict, and the cost approaches a rewrite. This is the strongest single argument for the fallback. |
| 3 | **The port does not converge.** The count of "not yet ported" marks has not fallen across three monthly merges while work on it continued; or at milestone 5 the Boa build passes under 70% (*proposed*) of the baseline in `dom/` and the failures have no few common causes. | Milestones 4 and 5 | The port | Servo's scripting code depends on SpiderMonkey's behaviour in more places than its imports show. |
| 4 | **The fork cannot keep up with Servo.** Two monthly merges in a row each need hand work in more than 100 (*proposed*) files of the scripting crates to keep the Boa build passing, after the stand-in has stopped growing. | From issue 9, each month; the first merge cost 2 files (section 10) | The port | Carrying Servo's DOM on another engine costs more each month than owning a DOM. The fallback trades that monthly cost for a one-off one. |
| 5 | **Boa cannot run the target sites acceptably.** After the library hot spots have been fixed, page-load script on the target sites still takes more than 10 times (*proposed*) what SpiderMonkey takes with `js_disable_jit`; or collection pauses stay above 100 ms on them with no route to collecting in steps; or engine faults that we cannot fix in our fork block more than 10 of the first 50 sites. | Milestones 5 and 10 | Boa | The fallback does not help. The choice is between investing in Boa (the roadmap's phase 3 brought forward, or collector work), another engine, or keeping SpiderMonkey behind the seam for longer. That is a decision about the all-Rust rule and belongs to the owner. |

**What is not a wall:** a milestone that takes long while its numbers still improve; a check that fails for one known cause; any one of the risks in section 7 coming true where its row says what to do.

**What carries over if we do fall back.** The parts of this plan that do not depend on Servo's `script` crate: the Boa fork and its changes, the collector model and the wrapper table of 4.1 and 4.7, the generator's Boa back end, structured cloning, the WebAssembly bridge, and every test layer of 4.9 except the engine-against-engine comparison. They are the engine half of any DOM built on Boa.

## 9. How the figures were measured

All commands run from the root of a checkout of `dev` at `5889985` unless they say otherwise. The scripts are in [`boa-swap/measure/`](boa-swap/measure/) and install nothing.

**Counts of files and lines** (2.1):

```sh
for c in script script_bindings script_webcrypto script_webgpu; do
  echo "$c $(find components/$c -name '*.rs' | wc -l) $(find components/$c -name '*.rs' -print0 | xargs -0 cat | wc -l)"
done
find components/script_bindings/codegen -name '*.py' | xargs wc -l
find components/script_bindings -name '*.py' -print0 | xargs -0 cat | wc -l
find components/script_bindings/webidls -name '*.webidl' | wc -l
```

**Which crates depend on SpiderMonkey:** `grep -rln --include=Cargo.toml -E '^js\b' components ports`.

**Occurrences** (the table of wrappers and memory): for each pattern `P`, `grep -rhoE --include='*.rs' "P" DIRS | wc -l` for the occurrences and `grep -rlE … | wc -l` for the files, with `DIRS` the four crates. The patterns, in the order of the table: `#\[dom_struct`, `\bDom<`, `\bMutNullableDom<`, `\bDomRoot<`, `\brooted!\(`, `\bHeap<`, `\breflect_dom_object[a-z_]*\(`, `\bJSTraceable\b`, `#\[no_trace`, `\bLayoutDom<`, `\bTrusted<` and `\bunsafe (\{|fn|impl)`.

**Imports from `js`:** `python3 docs/design/boa-swap/measure/js_surface.py .`

**WebIDL counts:** `python3 docs/design/boa-swap/measure/webidl_stats.py components/script_bindings /tmp/webidl-cache`. The second argument is a directory for the parser's cache.

**Generated code:** after `./mach build`, in `target/debug/build/servo-script-bindings-*/out`: `find . -name '*.rs' | wc -l`, the same with `-print0 | xargs -0 cat | wc -l`, and `grep -rhoE 'unsafe extern "C" fn' Bindings | wc -l` (likewise for `JSJitInfo` and `pub trait [A-Za-z0-9_]*Methods`).

**Boa and Wasmtime:** shallow clones of the two tags named at the top; every claim in 2.2 and 2.3 links to the file and lines it was read from. Boa's Test262 totals are the fields `a.t`, `a.o` and `a.i` of the linked `results.json`.

**Dependencies** (2.4): build the probe, then `python3 docs/design/boa-swap/measure/lock_compare.py Cargo.lock docs/design/boa-swap/probe/Cargo.lock`, and `cargo deny check` in the probe's directory with a copy of this tree's `deny.toml` beside its `Cargo.toml`. The probe's own manifest has no licence problem; the one licence error the first run printed was the probe itself, before it declared one.

**The probes** (2.5):

```sh
cd docs/design/boa-swap/probe
cargo build --release
target/release/worlds                 # 16 checks
target/release/nojit                  # 8 checks, under the ban
target/release/nojit plain            # 5 checks, without it
target/release/gcpause
target/release/bench bench/kernels.js
cd -
./mach run -d -- --headless --exit --output /tmp/k.png "file://$PWD/docs/design/boa-swap/probe/bench/page.html"
./mach run -d -- --headless --exit --pref js_disable_jit=true --output /tmp/k.png "file://$PWD/docs/design/boa-swap/probe/bench/page.html"
```

A headless servoshell prints console messages to standard output (`ports/servoshell/desktop/headless_window.rs:176`), which is how the page's timings were read. The probe has no `Cargo.lock` in the repository; it pins Boa and Wasmtime exactly and takes the newest compatible version of everything below them.

**Not measured, and said so where it matters:** real websites; anything on Windows; the web platform tests themselves (issue 4; recorded in [`boa-swap/baseline/`](boa-swap/baseline/README.md) afterwards); memory per real DOM node; Boa with `intl` switched on (`annex-b` was measured afterwards, in the same README); build time and binary size of the browser with Boa in it.

## 10. The first monthly merge, measured (issue 9)

**Which merge this is.** Issue 9 was written for the bump to Servo 0.10.0, expected around 1 January 2027. The first merge of Servo into `dev` did not wait for it: [decision record 0001](../decisions/0001-servo-fork-layout.md) was amended in the same pull request (#411, issue #406), so that a merge is made on our own schedule and not when Servo raises its version number. The merge is Servo's `main` at `482d1b1` (16 December 2026) into `dev`, as the merge commit `13790545` (on `dev` as `b49188fa`). It takes in 132 commits since the baseline `5118b4a` (9 December 2026): **seven days of Servo, not a month**, and 59 of the 132 commits touch the four scripting crates. Read every figure below as one week and one sample.

**What Servo changed in the four scripting crates** (`5118b4a` to `482d1b1`: Servo's side only, before anything of ours is merged in):

| Figure | Value |
| --- | --- |
| Files changed in the four crates | **155**: `components/script` 133, `script_bindings` 22, `script_webcrypto` 0, `script_webgpu` 0. 152 changed, 3 new, none deleted; 3,050 lines added and 1,543 removed. 136 are Rust files; the other 19 are the generator's three files and 16 WebIDL files |
| Of those, on the list of issue 8 | **13 of the 155**, which is 13 of the 49 files on the list (27%): `debuggerglobalscope.rs`, `globalscope.rs`, `htmlinputelement.rs`, `window.rs`, `windowproxy.rs`, `xmlhttprequest.rs`, `script_thread.rs`, `webdriver_handlers.rs`, `script_runtime.rs`, `script_module.rs`, `module_loading.rs`, `script_bindings/utils.rs`, and `event_loop/timers.rs` (next row). `workerglobalscope.rs`, which calls the engine by path and is on the second list (`etc/ci/engine_calls_by_path.txt`), changed too |
| The list itself | Still 49 files, and the by-path list still 4. Servo moved the function `active_script_fetch_info`, which calls `JS_GetScriptedCallerPrivate`, from `event_loop/timers.rs` to `scripting/fetching_options.rs`: the first file left the list and the second joined it. That is a move and not a new use of the engine. `etc/ci/engine_calls.txt` was changed by hand for it |
| New items imported from `js` | **0.** The 571 distinct items imported from `js` at the baseline are the same 571 at `482d1b1` (none added, none gone), and the 595 names that the files also spell out by path are the same 595. So the stand-in lacks **0** new items. What it lacks of the whole tree is unchanged by the merge: 413 of 705 names, [`milestone-3-check.md`](boa-swap/milestone-3-check.md) section 6 |
| `codegen.py`, `configuration.py`, `Bindings.conf` | +8 −1, +4 −0, and +26 −7 |
| WebIDL files added or changed | **16**: 2 new (`HyperlinkElementUtils.webidl`, `MathMLAnchorElement.webidl`) and 14 changed. The real set grows from 589 to 591 files |
| Files with a `use js::` statement | 797 at the baseline, 800 at `482d1b1`, 829 on `dev` before the merge and 833 after it (the difference is our own files and the pull requests that landed meanwhile). This is the plan's counter, `js_surface.py`, over the four crates; it counts `pub(crate) use ::js::…` in `script_bindings/lib.rs`. `git grep -l 'use js::' <ref> -- 'components/*.rs'` reads `use js::` as written, so it misses that line, and it also finds one file of ours outside the crates (`components/malloc_size_of/boa.rs`): 796, 799, 829 and 832 at the baseline, at `482d1b1`, on `dev` before and at the branch head |

**What the import count cannot see.** The count reads `use` lines, so a method that a file calls on an imported type is not in it. One such change is known. Servo took `MutNullableDom::if_is_some` out of `script_bindings/dom.rs` (it lent a reference that safe code could invalidate) and put `MutNullableDom::is_some` in; `components/script/dom/webgl/webglprogram.rs` calls it (`attached_shader_count`). The stand-in's `MutNullableDom` (`preck/js/src/boa/dom/mutable.rs`) still has `if_is_some` and has no `is_some`. Nothing fails yet, because `components/script` does not build on Boa before milestone 4; that is where it will show. Servo also changed `weakref.rs`, so that a weak reference can name a parent type of the object's class. That file has a hand-written twin for Boa (`boa/weakref.rs`, over `js::dom::WeakRef`), which says it does not copy Servo's `downgrade`; whether the new behaviour has to be matched shows in milestone 4. Of the 22 changed files of `script_bindings`, three have such a twin: `dom.rs`, `utils.rs` and `weakref.rs`.

**What needed work by hand, in the scripting crates.** Two files, both conflicts with changes of ours:

- `components/script/dom/serviceworker/serviceworker_manager.rs`: our `Option<JoinHandle<()>>` (the service worker's process and lifeline) against Servo's new `image_cache_factory` argument. Settled by taking both.
- `components/script_bindings/utils.rs`: Servo's new `DowngradeWeakFn` type, next to our `#[cfg(feature = "spidermonkey")]` on `DOMJSClass`, which is a change of the seam. Settled by taking both.

Nothing else in the four crates was edited by hand: `git show --remerge-diff` of the merge commit lists only these two there, the later commits of the branch changed none, and the merge of `dev` into the branch (which brought in other pull requests) was a clean text merge. The generator's Python needed nothing: `codegen.py` and `configuration.py` merged without a conflict. **The golden files of the generator's tests were regenerated by `UPDATE_GOLDENS=1`, 34 of them**, all SpiderMonkey's: 33 in the merge commit (36 added lines) and `TestWorkerGlobalScopeBinding`, which another pull request added meanwhile, in a later commit (1 line). Every added line is `downgrade_weak: None`, from Servo's new field of `DOMClass`, and no golden of the Boa half changed. They are regenerated and not edited, and are counted apart. Outside the four crates the merge needed 19 more conflicted files and 9 others (the pull request's own table lists them), none of them in `preck/js`.

**Whether the default build and the tests of both engines passed without changes to `preck-js`: yes.** The merge changed nothing under `preck/js`: `git diff 14f99cbf 13790545 -- preck/js` prints nothing (`14f99cbf` is `dev` before the merge), and nor does `git diff 1d2d29b3 b49188fa -- preck/js`, where `1d2d29b3` is the `dev` that the branch was finally brought up to. (The stand-in did change between the two, in the pull request of the global interfaces, which is not part of this merge.) With that tree, `Linux build and test` passed on the branch head `88568b09`, and again on `dev` after the merge, `b49188fa`, which has the same tree (`185c505b`). The job runs the default build and the smoke tests, `preck-js-check` and `preck-dom-check` with SpiderMonkey and with Boa, the same with Boa collecting at every allocation, the generator's glue tests under those three settings, and the rest of the tests in [docs/checks.md](../checks.md). The Python tests of the generator, which compare the two back ends (`python3 -m unittest discover -s components/script_bindings/codegen/tests`), passed in `Style`.

**The figure for risk R8 and for the fourth observation of section 8: 2 files of the scripting crates needed work by hand in the first merge.** That is 2 of the 155 that Servo changed; with the 34 regenerated golden files it is 36, and either is far below the 100 of observation 4. One of the two was a conflict with the seam's own change and one with a change of ours to the service workers. The figure is for the default build, which is the only build of `components/script` that exists: observation 4 asks for hand work "to keep the Boa build passing", and that can be measured only when milestone 4 has made `script` build on Boa. Until then it says what the SpiderMonkey build and the generator cost, and the stand-in's difference above is what the Boa build will meet first. R8's other half, that a change to the generator's SpiderMonkey half has to be repeated in the Boa half, was needed **0 times** this month: the change to `DOMClass` is in code that only the SpiderMonkey half writes (no Boa golden changed), and the other (`[CEReactions]` no longer applies to a getter, with the new setting `implicitCxGetters`) is in `CGPerSignatureCall`, which the Boa half builds on, so it follows without a change.

**What was not done here:** the web platform tests (the baselines of milestone 1 are to be recorded again after a merge, section 5), and a build of `components/script` on Boa, which does not exist yet.

**How to measure the next merge.** From a checkout that has `dev` and `servo-upstream`, with `OLD` and `NEW` the old and the new tip of `servo-upstream`:

```sh
CRATES="components/script components/script_bindings components/script_webcrypto components/script_webgpu"
git diff --shortstat $OLD $NEW -- $CRATES                       # files changed, lines added and removed
git diff --name-only $OLD $NEW -- $CRATES | cut -d/ -f2 | sort | uniq -c
git diff --stat $OLD $NEW -- components/script_bindings/codegen/codegen.py components/script_bindings/codegen/configuration.py components/script_bindings/codegen/Bindings.conf
git diff --name-status $OLD $NEW -- '*.webidl'                  # WebIDL files added (A) and changed (M)
mkdir -p /tmp/old /tmp/new
git archive $OLD $CRATES | tar -x -C /tmp/old
git archive $NEW $CRATES | tar -x -C /tmp/new
python3 docs/design/boa-swap/measure/js_surface.py /tmp/old | sed -n 1,5p     # files and distinct items at each end
python3 docs/design/boa-swap/measure/js_surface.py /tmp/new | sed -n 1,5p
git show --remerge-diff --stat <merge commit> -- $CRATES        # what was settled by hand
git diff --stat <dev before the merge> <merge commit> -- preck/js    # nothing, if the stand-in did not change
```

The files that Servo changed and that are on the list of issue 8 are the lines that `git diff --name-only $OLD $NEW -- $CRATES` has in common with `js_surface.engine_api_files` of each tree, the list at that end. The new items are the difference of the two sets of items that `js_surface.scan` reads; the new names spelt out by path are the difference of `names_on_boa.names_in` over `names_on_boa.sources` of each tree. When there are new items, `names_on_boa.py probe` and `report` say which of them the stand-in lacks.

## Sources

- [1] https://man7.org/linux/man-pages/man2/PR_SET_MDWE.2const.html — Linux manual page: PR_SET_MDWE (since Linux 6.3)
- [2] https://webassembly.github.io/spec/js-api — WebAssembly JavaScript Interface, Editor's Draft, 8 December 2026
- [3] https://tc39.es/ecma262/multipage/ordinary-and-exotic-objects-behaviours.html — ECMAScript Language Specification: Proxy object internal methods, the invariants of [[GetOwnProperty]]
- [4] https://html.spec.whatwg.org/multipage/nav-history-apis.html — HTML Standard: the WindowProxy exotic object, [[GetOwnProperty]]
- [5] https://learn.microsoft.com/en-us/windows/win32/api/winnt/ns-winnt-process_mitigation_dynamic_code_policy — Microsoft Learn: PROCESS_MITIGATION_DYNAMIC_CODE_POLICY
