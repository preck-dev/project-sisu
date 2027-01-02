<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Milestone 8: WebAssembly on Wasmtime's interpreter

- **Status:** proposed; the code of its first part is not merged before this has had a second review
- **Date:** 26 December 2026
- **Issue:** [#1828](https://github.com/preck-dev/project-sisu/issues/1828)
- **Builds on:** [the plan](../boa-swap.md), 4.5 and 4.8; [decision record 0003](../../decisions/0003-boa-and-wasmtime.md) (Wasmtime 48, unchanged, from crates.io)

## In short

| Question | Answer |
| --- | --- |
| Where is it? | The engine half is `preck/js/src/boa/wasm/`: all of Wasmtime, and all `unsafe`. `script` has the WebIDL interfaces and calls it. Nothing outside `preck-js` names Wasmtime |
| Who allocates a memory? | Wasmtime. No `MemoryCreator`. A memory never moves |
| How does a growing memory detach its buffer? | Its buffer is host memory (6a-1); every change of the size is looked for at each crossing from Wasm to script |
| How does a call cross with `Send + Sync`? | A host function holds only a number and types. What it needs of script is in a thread-local stack of entered calls. There is no `unsafe impl Send` |
| What does a trap become? | `WebAssembly.RuntimeError`; a full stack, `RangeError` |
| What does an interrupt become? | The same end as a script's: Boa's interrupt error, which no `catch` sees |
| Is it on? | Yes, since issue 1953: the preference `dom_webassembly_boa_enabled` is on by default. A release of the window has it only with content processes and the lockdown (`--sandbox`) (issue 2131, [download.md](download.md)). What is accepted with that is at the end of section 7 |

## 1. What is built in which part

| Part | What |
| --- | --- |
| 8-2 | `validate`, `compile`, `instantiate`, `Module` (with `exports`, `imports`, `customSections`), `Instance`, functions in both directions, `CompileError`, `LinkError`, `RuntimeError` |
| 8-3 | `Memory`, `Table`, `Global`, `externref` |
| 8-4, 8-5 | `Tag`, `Exception`; the streaming forms, `Module` in a message |

## 2. The interfaces

**On by default:** the namespace and its interfaces are behind the preference `dom_webassembly_boa_enabled`, which is on since issue 1953. `js_wasm_enabled` stays SpiderMonkey's alone.

They are written as WebIDL and go through the generator, in a file that begins `skip-unless ENGINE_BOA`. `run.py` sets `ENGINE_BOA` from its `--engine`, not from the Cargo features: with both features on, SpiderMonkey wins, and its build must not get a second `WebAssembly`. SpiderMonkey's generated code does not change.

The WebIDL parser does not know `[LegacyNamespace]`, and `Module` and `Instance` must not be names on the global (code that Emscripten writes reads a global `Module`). The Boa back end takes the namespace from `Bindings.conf` instead: the interface object is moved from the global to the namespace object when the realm is made, before any script runs, and its class string is `WebAssembly.Module`. The three error types are not WebIDL; `preck-js` defines them on the namespace at the same moment.

## 3. Store and engine

- **One `Engine` for the process,** with the target `pulley64`. Cranelift runs, and writes bytecode only. `signals_based_traps` is off: Pulley checks its bounds itself, and Wasmtime then installs no signal handler in a process that has its own. There is no `WebAssembly` where pointers are 32 bits: Boa's DOM is not built there.
- **The engine names every feature, on or off,** and leaves none to Wasmtime's defaults: they turn on more than the switches suggest and change between versions.
  - On: mutable globals that are imported or exported, sign extension, saturating conversion from floating point, multi-value, bulk memory, reference types, `externref` (which Wasmtime calls the GC types, and takes only with its `gc` feature), typed function references (`call_ref`, `(ref $t)`), multiple memories, exceptions (`try_table`, not the legacy instructions), tail calls, extended constant expressions, SIMD and relaxed SIMD (`v128` cannot cross into script).
  - Off: the garbage collection proposal (struct, array and `i31` types), the legacy instructions for exceptions, threads and shared memory, `memory64`, custom page sizes, and the proposals beyond them (stack switching, wide arithmetic, memory control, custom descriptors, compact imports, shared-everything threads, the component model). Branch hints are not read.
  - **What `gc` adds.** The features `gc` and `gc-drc` of Wasmtime: no new crate, and 242 KB (2.1 %) on a release program that holds Wasmtime 48.0.12 alone and little of its own (11,528,568 to 11,770,216 bytes, stripped, Linux x86-64). The collector is deferred reference counting: the objects in its heap are references to values of script, which refer to nothing in that heap, and exceptions (section 6a), which cannot be changed and so refer only to older objects. So there are no cycles for it to miss.
  - Test: `preck/js/tests/wasm_bridge.rs`, `the_features_are_the_ones_written_down`, one small module for each: those for features that are off are refused by `validate` and by `compile`, those for features that are on pass `validate`, and in `validate_agrees_with_compile` also compile. `validate` checks against the same list itself: Wasmtime's `Module::validate` accepts compact imports, which compiling refuses. A feature that an update of Wasmtime adds fails `every_feature_is_on_or_off` until it is put on one of the two lists.
- **One `Store` for each realm,** made at the first use that needs one: a memory, table, global, tag or instance, not with the realm. Wasmtime gives each store a stack of 512 KiB for its interpreter, and few realms use WebAssembly (issue #2536). The error types are made with the namespace all the same, and need no store. Test: `preck/js/tests/wasm_store.rs`. The realm's host data holds a counted handle to the realm's state, and the state **owns** the store. Nothing drops a store while something holds its state: not the teardown of its global, not the removal of its frame. It is freed by the collector when the last holder is gone. A buffer of another realm therefore keeps a whole store alive, which is accepted. **A limit:** Wasmtime frees no instance before its store, so a page that instantiates again and again grows until it is left or reaches the limits of section 7. The same holds for a `Memory`, `Table` or `Global` that script makes and drops.
- **The store holds no JavaScript value.** The functions that are imported, and the function objects of exports, are in the realm's state, which Boa's collector traces; the store knows them by their index.
- **An object of another store never reaches Wasmtime,** which panics on one. A function of another realm that is imported is called as any JavaScript function. An exported function of the same store is linked directly, and a signature that differs is a `LinkError`. The bridge asks which store a memory, table or global is of before it hands it over: of another, an import is a `LinkError`, and `Table.prototype.set` or `grow` with an exported function of another store is a `TypeError`. That is a known difference from the standard. Test: `preck/js/tests/wasm_memory.rs`, `an_object_of_another_store_is_refused`.

## 4. A call, in both directions

A host function given to Wasmtime must be `Send + Sync`, and nothing of Boa's is. The host function captures the number of its JavaScript function and the types of its results. Everything else is in one module, `wasm/bridge.rs`.

**Each entry into Wasm has a slot of its own** on a thread-local stack: the pointer to Boa's `Context`, the realm's state (which keeps it alive for the call, so script may remove the frame that owns the store), the `Caller` of the host function that is running for this entry, and the exception on its way through this entry. Nothing of this is in the realm's state, where a second level would overwrite it. A drop guard sets and takes back each of them, so a return, a trap, an interrupt and a panic that unwinds through Wasmtime all leave the stack as it was.

- **Script to Wasm.** The arguments are converted first (this runs script). The store is taken, the entry is pushed, the function is called, the entry is popped, and its exception is taken from it, once.
- **Wasm to script.** The host function puts its `Caller` into the top entry, which is the one it was called for. It takes it back by the same drop guard, only after the result of the script has been converted: converting runs script too (`valueOf`, the iterator of a result of several values).
- **Every access to a store while script runs** (a call, `new WebAssembly.Instance`, `buffer`, `grow`, `get`, `set`, `value`) goes through one function. It looks for the top-most entry **of that realm** that has a `Caller`, and takes it for the length of the access; with none, it borrows the store. So script of realm B inside a host function of A reaches A through A's `Caller` and B through B's store. A store that is taken with no `Caller` to lead to it is a `RangeError`, never a panic.
- **An exception** of the JavaScript function is kept, as Boa's `JsError` and not as a value, Wasm is unwound with a marker error, and the same `JsError` is returned on the other side. So what is no value, the interrupt first, crosses as itself at every level and stays uncatchable.
- **Depth.** At most 256 entries; then a `RangeError`. And 512 KiB of the thread's stack must be left (`stacker::remaining_stack`, which Boa's parser uses too), looked at before each entry **and again before a host function enters script**, so that what Boa then recurses natively, up to its own limit, starts with no less than that. A script thread has 8 MiB (`SCRIPT_STACK_SIZE`), a worker's too. `max_wasm_stack` is 512 KiB.

The `unsafe` is two dereferences, of the `Context` and of the `Caller`, both in that module. Its rule: the reference that a pointer was made from is not used while the pointer is.

**A function that is exported again is the same object.** Wasmtime gives an imported function another address in each instance that imports it, so an export whose index is that of an import is given the object that the import was linked to. A function read out of a table has the same trap, and there is no index to go by: a function is known by the two words of its `VMFuncRef` that every copy of it has, the call from the host and the context. That reads Wasmtime's own layout, which is why the version is pinned, and `a_function_read_from_a_table_is_the_exported_one` fails if it changes. A function that was never exported is named `"0"` when it is read out of a table (**a known difference:** the standard names it by its index).

**The error types** are made with the namespace, which can be after any script of the realm ([`late-interfaces.md`](late-interfaces.md)). They are native functions made of the realm's intrinsics: no script runs for it, so they do not depend on the page's built-ins, and a request to stop that is pending neither stops it nor is lost.

Tests, `preck/js/tests/wasm_bridge.rs`, on a plain Boa context:

- `the_outer_level_goes_on_after_the_inner_one_returns`, `…_throws`, `…_traps`, `…_panics`: script, Wasm, script, Wasm, script; after each the outer script calls into Wasm again and instantiates.
- `a_call_reaches_the_store_of_its_own_realm`: two realms, in each other's host functions.
- `a_result_converted_by_script_reaches_the_store`: the `valueOf` of an import's result, and the iterator of a result of several values, call an export of the same instance and instantiate a module.
- `recursion_between_script_and_wasm_is_a_range_error`: without end, on a thread of 8 MiB, in the debug build, on Linux and Windows; and at the innermost of 200 levels, callbacks of built-ins nested as deep as Boa lets them. Each ends in a `RangeError` and no stack overflow.

- `a_function_that_is_exported_again_is_the_same_object`, and `the_first_use_is_not_stopped_by_an_interrupt_or_a_limit`.

The file also runs once under AddressSanitizer, in a job; the result is in the pull request.

## 5. Traps and interrupts

| What | What script gets |
| --- | --- |
| A trap (`unreachable`, a bound, a division by zero, a call through a wrong type) | `WebAssembly.RuntimeError` with Wasmtime's description |
| The Wasm stack is full | `RangeError`, as for script |
| A `start` function traps | The same, from `instantiate` |
| The host interrupts | Boa's `RuntimeLimitError::Interrupted`: no `catch` or `finally` runs |

**Interrupting a loop.** Pulley does not read Boa's flag. The engine has epoch interruption: `request_interrupt_callback`, which sets the flag, then adds one to the engine's epoch. Every running store's callback looks at its own thread's flag: set, it ends with the interrupt; not set, it goes on. A call that begins while the flag is set ends at once. No timer thread runs.

Tests, `wasm_bridge.rs`: `an_interrupt_ends_a_loop`, and `an_interrupt_passes_every_level_uncaught`: script with `try`, `catch` and `finally`, Wasm, a host function, script with the same, a loop in Wasm; no `catch` or `finally` runs at either level, and the outer entry ends with the interrupt.

## 6. Memory, tables and globals

- **Wasmtime allocates.** A `MemoryCreator` would move the allocation to us and leave the hard part, a JavaScript buffer over bytes that Boa does not own, as it is; 6a-1 builds that.
- **A memory never moves:** `memory_may_move(false)`, with `memory_reservation` of 4 GiB, which holds the largest memory of 32 bits, and no guard (Pulley checks). A buffer that was not yet detached points at memory that is still there, so a mistake in detaching is a wrong value of `byteLength`, not a use after free.
- **The handle.** Script's `Memory`, `Table` or `Global` holds an object of the engine that names the realm's state and a place in its list (`wasm/bridge/objects.rs`). The state knows which object script has for it, so an import finds it again and an export of an import is the same object.
- **Detaching by growth.** `memory.grow` inside Wasm tells nobody. The state lists the buffers that are attached, with the length each has. When a host function is entered and when a call ends in any way, a buffer whose memory has another size is detached. `Memory.prototype.grow` detaches always, for `grow(0)` too. **A known difference:** `memory.grow 0` inside Wasm does not detach.
- **Detaching by script is refused.** The buffer's detach key is the handle: `transfer` and a transfer by `postMessage` or `structuredClone` throw a `TypeError`.
- **A buffer keeps the state, and so the store, alive,** through that same key, which Boa's collector follows.
- **Resizable.** `toResizableBuffer` gives a resizable buffer over the same bytes (a `TypeError` with no maximum); `toFixedLengthBuffer` goes back. Each detaches the buffer it replaces. A resizable buffer is not detached by growth: it gets the new length at the same crossings. Its `resize` grows the memory, by whole pages and never smaller (a `RangeError`).
- **Missing and `undefined`.** `set(0)` and `grow(1)` take the type's default, `set(0, undefined)` takes `undefined`: two operations in the WebIDL.

Tests, `preck/js/tests/wasm_memory.rs` unless said:

- `a_constant_global_of_a_narrower_type_links`: an immutable global may be of a narrower type than the import asks for, a mutable one may not.
- `a_memory_does_not_move_when_it_grows`: the address is the same up to the maximum, and beyond it `grow` gives -1.
- `a_buffer_of_a_memory_cannot_be_detached_by_script`: each of the ways above.
- `a_buffer_outlives_the_frame_of_its_memory`, a page test: the parent keeps an iframe's `memory.buffer`, removes the frame, collects, and reads and writes.
- `a_memory_grows_under_a_sort_of_its_bytes`: the comparator of `sort` of a `Uint8Array` over the memory calls an export that grows it. It ends without a panic.

## 6a. Tags and exceptions

- **A `Tag`** is one of Wasmtime's, in the store of its realm, and counts as a global: it stays until the store goes. Imported and exported, it is the same object.
- **An `Exception` of script's** holds its tag and its values as JavaScript values. Nothing of it is in the store, so script can keep none of the heap of references alive. It is made there each time it is thrown into Wasm, and read back when it leaves.
- **What a host function throws** goes into Wasm as an exception: an `Exception` of the realm's with its own tag, anything else with `WebAssembly.JSTag` and the value as an `externref`. The interrupt and Boa's limits are no values: they unwind as before, and no `catch_all` sees them. A trap is no exception either. If the heap of references has no room, the error unwinds without Wasm catching it.
- **It comes out as it went in:** an entry remembers the last 16 that its host functions threw. **A known difference:** an exception that Wasm keeps beyond that, or beyond the call, and throws again is a new `Exception` object (one of `JSTag` is still the same value). An `Exception` or `Tag` of another realm is a value like any other to Wasm. **A known difference:** an `Exception` with a `v128` or `exnref` value cannot be made again from script's side, so one that passes through script comes back into Wasm under `JSTag`, and its own tag no longer catches it.
- **A `Tag` of script's has at most 1,000 values,** as a type of a module has.
- **A `throw` of Wasm's own that the heap of references has no room for** is a `RangeError`, and ends a start function as a trap does: the instance stays and stays counted.
- **`stack` is `undefined`,** with `traceStack` too.
- **Compiling:** what a tag of many values and many handlers cost to compile falls on the compiler process and its limits (section 7).

Tests: `preck/js/tests/wasm_exceptions.rs`; the DOM objects in `tests/boa/wasm-compile/run.py`.

## 7. What a page may make it take

A `ResourceLimiter` on every store counts, and the counts of a process are shared by its stores. The numbers are fixed until a content process has a memory budget of its own.

| What | A realm | A process |
| --- | --- | --- |
| Bytes of all linear memories | 2 GiB | 4 GiB |
| Memories | 100 | 1,000 |
| Tables | 100 | |
| Elements of all tables | 10,000,000 | |
| Globals that are not a module's own | 100,000 | |
| Bytes of the heap of references | 16 MiB | |
| Instances | 1,000 | |
| Bytes of one module | 16 MiB | |

- A limit that is met, and a reservation that fails, is a `RangeError` from `instantiate`, `new` or a `grow` of script, and -1 from `memory.grow`. Never a panic.
- **The heap of references** (`externref`). Wasmtime has one for a store, which is a realm's, not one for an instance. It is reserved at 16 MiB and never moves, so it cannot grow over that; what it grows by counts as bytes of memory of the realm and the process too. The value itself stays in Boa's heap, in a list of the realm's state; Wasmtime holds its number, and the number is given back when Wasmtime's collector drops the reference. That collector keeps every reference that was passed into Wasm until it runs, and by itself runs only when the heap is full (or from compiled code that reads tables and globals), so the bridge runs it too: when as many references were made since its last run as that run left, and at least 128. A value that Wasm has let go of can so stay until then. When the heap is full it is collected, and if every reference is alive, making one more is a `RangeError`. Tests in `wasm_memory.rs`: `a_value_that_was_only_passed_to_wasm_is_let_go`, `a_reference_that_wasm_has_dropped_leaves_room` (2,000,000 one after the other) and `references_over_the_heap_are_a_range_error`.
- **A cycle that runs through a reference** (a value that holds the instance that holds it) is collected only with the realm: risk R7.
- **The counts of the process are given back.** Wasmtime does not tell a `ResourceLimiter` that a memory or a store was freed. So the limiter is the store's data: when a realm's state is collected, its store drops it, and it takes the realm's bytes and memories off the process's counts. An instantiation that is refused gives back what it took: its instance, memories and tables. Wasmtime counts those three itself and never takes them back, so its own limits on them are out of reach, and the counts are ours. An instantiation that traps, or whose import throws in the start function, keeps them: the store holds the instance. A growth that was allowed and then failed (`memory_grow_failed`) gives its bytes back; Wasmtime calls that also for a growth over the limits of the memory's type, which it never asked about, and then nothing is given back. The counts are atomic: workers have stores on other threads.
- **Before a limit of the process refuses, the thread's heap is collected** (issue 2512). What a removed frame or a page that was left holds of the bytes, the memories and the code comes back only when the collector takes its realm. So `new WebAssembly.Memory`, an instantiation, `memory.grow` (of script and of Wasm) and a compile that find no room collect and try once more, and only then refuse. A limit of a realm collects nothing: its realm is alive.
  - **A loop of refused requests makes few collections.** For each of the bytes, the memories and the code, only the 1st, 2nd, 4th, 8th, ... time that a thread finds no room does it collect. The count begins anew only when a realm of the thread gives back some of the same kind and what was last refused then fits the process's limit (issue 2522): a page cannot begin it anew by dropping frames that hold something else, or less than it asks for. So *n* refused requests with nothing that helps in between make about log2 *n* collections. A page that fills the process, lets go of enough and fills it again is collected for again each time. The price: after a loop that freed nothing, a later request may be refused without a collection, until one of the engine's own collections gives enough back.
  - **A collection inside a call from Wasm** (`memory.grow` of Wasm) is safe, as one at an allocation of an imported function is: the running realm's state is rooted by its entry, a collection frees only other stores, and Boa's collector finds roots by counting handles.
  - **Code** is taken on a compile thread, which has no heap to collect. So there the loaded module is sent without a share (`Refusal::CodeFull`), and the script's thread collects and takes it (`wasm::settle`). At most 256 MiB of such code waits for one thread (the one that asked for the compile), and 1 GiB in the process; over either, a `RangeError` at once. So one thread that is busy and does not come to its modules leaves the others their room. Four such threads do not.
  - **What it does not reach:** a collection is of one thread. What another thread's garbage holds (a worker, a frame of another origin) comes back when that thread collects.
- **When the counts come back.** A realm that nothing uses is freed while its context lives, so its counts can come back then; the rest come back when the context goes, with its thread. The test makes a context each round.
- **In the browser, the memories of a removed frame are given back** (issue 2120). [`wasm-frames.html`](../../../tests/boa/window-proxy/wasm-frames.html) makes and removes 100 frames one after the other. Each makes 50 memories, one of them of 256 MiB, uses them and an instance, and is removed while another `instantiate` is on its way: all together five times the memories and six times the bytes that the process may have. Measured on 27 December 2026 (`dev` at `9a7ea3168c`, Linux, debug builds, one process): all 100 frames made their memories on both engines. With no collection asked for, 2 to 5 removed windows were alive on Boa at each tenth frame and 2 on SpiderMonkey; after asking for one, 1 and 0. The resident memory of the Boa process, read each second, was 1.66 GB at the first reading, 1.75 GB at most and 1.68 GB at the last (SpiderMonkey's run lasted two readings, 0.36 GB). Nothing that holds a removed realm was found. The page runs in the Linux checks on both engines.
- **Every limit that is met is written to the log**, once per process, as the error `WebAssembly limit: …`, also where the page catches the `RangeError` or gets -1: the counts of the table above, the depth of calls (section 4), the compiler's limits and the heap of references. The line names the limit and nothing of the page. It is an error so that a content process of a release build, which logs nothing below that, writes it too. A page that meets a limit again and again writes one line. The run of the target sites ([`visit.py`](../../measurements/boa-sites/visit.py)) lists each limit with the sites that met it. Test: `preck/js/tests/wasm_limits_log.rs`.
- **What compiling may take** is below. A module of more than 16 MiB is refused with a `RangeError` before Cranelift sees it (`validate` still answers). The limits of the JavaScript interface on what is inside a module (a function body of 7,654,321 bytes, 1,000 parameters, 50,000 locals) are wasmparser's and are part of validation.

Tests: `preck/js/tests/wasm_limits.rs`: `memories_and_tables_are_refused_at_the_limit` (the `RangeError`, and a smaller module then works), `a_module_over_the_size_limit_is_a_range_error`, and `the_counts_of_the_process_are_given_back` (1,100 rounds of a new context with a 64 MiB memory, dropped and collected: every round succeeds, and the counts end where they began). In `wasm/limits.rs`, on the limiter itself: `a_growth_that_failed_gives_its_bytes_back`, `a_growth_over_the_type_gives_nothing_back`, `what_a_refused_instantiation_took_is_given_back`. `preck/js/tests/wasm_limits_collect.rs` holds that a collection comes before a refusal, also from `memory.grow` of Wasm, and counts the collections of loops, also of loops that drop realms in between; `code_that_is_garbage_is_collected_before_a_module_is_refused` (`wasm/compile.rs`) does it for code. In `wasm_limits.rs` too: `a_refused_instantiation_takes_no_instance_and_no_table` and `a_start_function_whose_import_throws_keeps_the_instance`.

**Compile time and memory.** Wasmtime cannot cancel a compile, and an allocation that fails in it ends the process. So no module is compiled in a process that runs pages: each is compiled in a **process of its own** (issue 1990), which the system holds to limits and which is ended at one. The page's compile threads (issue 1890) ask for that process and wait.

**Threads** (`wasm/compile.rs`). A process has two, and no more; the script's thread only waits.

- `compile` and `instantiate` of bytes resolve their promise by a task of the networking task source. The page goes on meanwhile. `instantiate` reads the imports when the module is there, as the standard orders it.
- `new WebAssembly.Module` waits where it stands, and looks at the interrupt flag every 10 ms. Set (the thread is told to end, a worker is terminated, the last handlers of a closed tab have had their time), the wait ends with Boa's interrupt, which no `catch` sees. The flag is looked at before a compile starts, too.
- A compile that nobody waits for is not started: after an interrupt, and when the global's tasks are cancelled (the page is left, the worker closed). For one that has started, the first process is told to stop it, and its compiler is ended.
- The copies of the modules that wait or are compiled are at most 128 MiB for the process, 64 MiB for one tab, with its frames and workers (a shared worker counts for the tab that started it); over that, a `RangeError`. A tab that has nothing waiting is given one module even when the 128 MiB are taken. The threads that compile take from each tab in turn.
- The streaming forms compile here too. They read the whole body first, then check the policy and compile: nothing is compiled while the response still arrives. `tests/boa/wasm-compile/run.py` holds what they refuse.

**The compiler process.** `preck-wasm-compiler` is a small program of its own, with Cranelift; the browser is built without it. `./mach build --features boa` builds it and puts it beside the browser. The first process starts one for each module, at the asker's request (a locked-down content process may not start a program; [check 68](../process-broker/1990-compiler.md)). The module goes to it and the compiled code comes back over two channels of the asker's own; the first process keeps neither end.

**Why the asker can trust the code.** `Module::deserialize` runs what it is given. The code is that of a process which was locked down before it received anything, which was given the bytes of the one module of the one asker and nothing else, and which ends afterwards. A compiler that such bytes took over can do to the asker only what those bytes could do with Cranelift inside the asker. The asker also checks that the reply is of its bytes (SHA-256), is compiled code for the same settings of the engine, and has the module's imports and exports: guards against faults of our own, not against a taken-over compiler.

**With the process split off** (today's default) the asker is the first process. The compiler then gives limits on time and memory, and **no isolation**.

| | Limit | Held by |
| --- | --- | --- |
| Memory of one compiler | 2 GiB | Linux: `RLIMIT_DATA`; Windows: the job of the process |
| Processor time of one compiler | 60 s | Linux: `RLIMIT_CPU`; Windows: the job of the process |
| Wall time of one compiler | 180 s | The first process |
| Threads of one compiler | Linux: 1. Windows: 16 | Linux: its system call filter refuses a new one. Windows: the first process counts them every 100 ms ([what that does not hold](../process-broker/1990-compiler.md)) |
| Compiled code that is sent and loaded | 256 MiB | The compiler, which sends no more, and the asker |
| Compilers at once | 2 in the browser; 2 of one process running or waiting | The first process |

At a limit the compiler is gone and the page gets a `RangeError`; nothing else ends. There is no other way to compile: on a system where no compiler can be locked down (macOS among them) every module is a `RangeError`.

`preck/wasm-compiler/tests/process.rs` compiles the slow and large shapes of the reviews of issue 1890 (`tests/shapes/`), each in a compiler process under these limits: every one is compiled or ends at a limit. It runs in a release build on Linux and Windows for a release pull request (the workflow `Release checks`, issue #2121; [the times](../../measurements/wasm-module-shapes.md)).

**Times,** on a shared Linux x86-64 build machine, release build, one run each. Before: the same compile in the asking process. After: from the start of a compiler process to the loaded module.

| Module | Before | After | Of which the start |
| --- | --- | --- | --- |
| Small (under 1 KiB), first start | 1.2 ms | 10.9 ms | 9.1 ms |
| Small (under 1 KiB) | 0.8 ms | 55.6 ms | 53.7 ms |
| Large (11.4 MiB) | 4.3 s | 5.4 s | 16 ms |

Cranelift's optimisations are off (`OptLevel::None`): with them the shapes a real program has take over 1 s on a 32-core machine.

- **What one page can still do:** keep the threads busy. The tabs whose compiles wait are served in turn and one has at most half of the 128 MiB, so another tab waits for the compiles that run, up to a minute and a half, not for all that are queued. Each tab has its turn, so many tabs that all compile make the wait longer. A `new WebAssembly.Module` of a closed tab whose thread another page shares (`window.open`) is not interrupted and waits until the compile ends.

**`WebAssembly` is on by default** (issue 1953). Accepted with that:

- **With the process split off, today's default, the compiler gives limits on time and memory and no isolation:** the compiled code is loaded into the one process that runs the pages.
- **With the process split off the shares of issue 2070 do not apply:** a compile waits in turn by window, so every window that a page opens has a turn of its own, and its own half of the 128 MiB of waiting modules.
- **With content processes, a worker manager's share can lag:** a shared or service worker manager moves to the share of a tab of its own site only when such a tab's pages connect to it or ask for a job or match; until then its compiles wait in the share of the tab that started it. Likewise, when the tab whose share it has is closed or leaves the site, it keeps that share until a page of another tab of the site does one of these; if the person had opened that tab, only another tab that the person opened counts.

A window that a page opened counts towards its opener's share of the compilers (done, issue 2070; [check 68](../process-broker/1990-compiler.md)).

## 8. Compiling, and what a page may run

- `compile` and `instantiate` copy the bytes at the call. `instantiate(bytes, …)` reads the imports once the module is compiled, as the standard orders it.
- `is_wasm_evaluation_allowed` of the content security policy is asked before compiling; refused is a `CompileError`.
- **A known difference:** `instantiate(module, imports)` runs the start function during the call; the standard does it in a task after the call.
- `v128` cannot cross: a `TypeError` at the call. `externref` crosses as itself, `null` as the null reference; a function reference is `null` or an exported function of the realm. A module that uses what section 3 leaves off does not compile.
- **Known differences:** Wasmtime does not compile a `br_table` with more than 65,520 targets, or a module with a custom section named `webidl-bindings` or `wasm-interface-types`. In the standard both compile. Here `compile` gives a `CompileError` and `validate` gives `false`, so that the two agree. Test: `preck/js/tests/wasm_bridge.rs`, `validate_agrees_with_compile`.
- **A module over 16 MiB** (section 7): `validate` answers as for any other, `true` if it is a module, while compiling it is a `RangeError`. The cap is a limit on compiling, not on what a module is.

## 9. Checks

- `preck-js`: the tests named above, and the check of the ban (`tests/no_new_machine_code.rs`) runs the same API under `PR_SET_MDWE`.
- `wasm/jsapi/` on both builds, with the Boa run under the ban and the preference on; the figures are in the pull request. SpiderMonkey's run has its compilers ([`boa-swap.md`](../boa-swap.md), 4.5: without them it has no WebAssembly).
- Since `WebAssembly` is on by default (issue 1953): `tests/boa/wasm-compile/run.py` in one process, with `--multiprocess` and with `--multiprocess --sandbox`, on Linux and Windows; `content-security-policy/wasm-unsafe-eval/` against the list of failures on the Boa build, on Linux; `wasm_limits.rs` and the tests of `preck-wasm-compiler` on Linux and Windows.

**What the gate counts** (decided on 27 December 2026): 95% of what SpiderMonkey's default build passes in `wasm/jsapi/`, `wasm/webapi/` and `wasm/serialization/`. Measured that day, with the preference on:

| Directory | Boa passes, of SpiderMonkey's passes |
| --- | --- |
| `wasm/jsapi/` | 2,294 of 2,517 |
| `wasm/webapi/` | 1,117 of 1,119 |
| `wasm/serialization/` | 52 of 52 |
| All three | 3,463 of 3,688 (93.9%) |

`serialization/` was run on `dev` (8d1d0b29b85), the other two with the realm of `new.target` on top of it. The 225 that do not pass:

| Why | Number |
| --- | --- |
| Off: the garbage collection proposal (`jsapi/gc/`) | 76 |
| Off: JavaScript promise integration (`jsapi/jspi/`) | 40 |
| Off: the legacy instructions for exceptions | 9 |
| Missing: the JavaScript string built-ins (`jsapi/js-string/`) | 86 |
| `Error.isError`, which Boa had behind its `experimental` feature (on since pin 4045f18a; not run again) | 12 |
| Wasm as an ES module (source phase, under a content security policy) | 2 |

Without the 125 that are off it is 3,463 of 3,563 (97.2%). `wasm/core/` is not in the figure: its harness first makes a `memory64` table, and checks results with modules that use garbage collection types. With a harness that needs neither ([#2092](https://github.com/preck-dev/project-sisu/issues/2092)), Boa passes 99.89% of what SpiderMonkey's build passes in `wasm/core/` with the features that are on, and none of those that are off has to come before the switch: [the features that are off](wasm-features.md).

## 10. What can go wrong

| Risk | What would show it |
| --- | --- |
| A cycle through both collectors is never freed (R7): an imported function that holds the instance that imports it. Both are of one realm, so it goes with the global | Memory of a page that instantiates often |
| The limits of section 7 are too low for a site | A `RangeError` on the target sites |
| With the process split off, all sites are one process and share its 4 GiB and 1,000 memories: one page can leave none for the others | A `RangeError` while another tab holds much |
| Something keeps the realm of a removed frame (section 7 found nothing that does): a page that makes many frames with memories reaches the process's limit | `wasm-frames.html` fails; a `WebAssembly limit:` line in the log after much navigation in frames |
| Tables and instances have a limit for a realm and none for the process | Memory of a page with many frames |
| Pulley is too slow for a site | The runs of the target sites |
| A module takes more to compile than a compiler process is given (section 7) | A `RangeError` on the target sites |
