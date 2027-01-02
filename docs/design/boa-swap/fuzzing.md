<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Fuzzing of the WebAssembly bridge (issue #2122)

## The two targets

They are in `preck/js/fuzz` (`cargo-fuzz`, with AddressSanitizer). Their harnesses are in `preck/js/tests/wasm_fuzz`, and `preck/js/tests/wasm_fuzz.rs` runs them with a few fixed inputs in every change, so that a change of `js::wasm` cannot leave them behind.

| Target | What the input becomes | A finding is |
| --- | --- | --- |
| `bridge` | Two modules with imports, exports, a memory, a table, a global and tags of chosen types, and script in two realms: calls in both directions and into each other, `instantiate` with right and wrong imports, the functions behind the constructors and methods of the API, buffers of memories, exceptions, collections and the interrupt. Values run script while they are converted (`valueOf`, iterators, proxies, host functions) | A panic; a fault that the sanitizer reports; an export of one number type that gives another value than the standard says; a realm that does not give its memories back |
| `module` | Two modules as bytes: `validate`, compile, the checks of a compiler's reply (`preck-wasm-compiler`, `load`), reading the sections, linking | A panic; a fault that the sanitizer reports; a reply accepted with another hash or other names, or refused for its own module; `validate` accepting what does not compile |

What they do not reach:

- `script`'s side of the API: the WebIDL interfaces, the reading of a descriptor such as `{ initial, maximum }`, promises and the streaming forms. It needs the whole browser; the web platform tests are what tries it.
- Changed compiled code. Loading runs what it is given, so the target gives `load` only code as the compiler made it, the code of another module, and bytes that Wasmtime does not take for a module.
- A compiler process and the messages to it. The compiler runs in the fuzzer's process.
- Exports of the modules of the target `module` are not called, and a module with a start function is not instantiated: it may run for ever.

## Running them

```sh
bash preck/js/fuzz/run.sh bridge 36000 8 ~/wasm-fuzz    # target, seconds, workers, what is kept
bash preck/js/fuzz/run.sh module 36000 8 ~/wasm-fuzz
```

Linux. The fuzzers are built with Pulley's tail loop, as the browser's optimised builds are ([issue #2677](https://github.com/preck-dev/project-sisu/issues/2677)). The script installs `cargo-fuzz` if it is not there, takes the versions of the browser's `Cargo.lock` and Boa pin, and writes the first inputs. The inputs that found new code stay in the last argument's `corpus` for the next run. The seconds include loading the kept inputs: a short run over a large corpus may try nothing new (in `logs`, `DONE` at the same number as `INITED`). A run counts if the script exits 0. A finding stops only the worker that made it, so that run does not count its full hours. A finding is in `artifacts`; `WASM_FUZZ_SHOW=1` with the program of `bridge` and that file writes out its script.

**Where.** On a machine whose logs and files are not public. A finding, its input and its log stay private until the fault is mended.

## How long, and how often

- **Before the first release with `WebAssembly` on:** each target has run 200 processor hours in total (8 workers for a night of 10 hours are 80), with every finding mended, and the last 80 hours with no finding, on a tree whose `js::wasm`, `preck-wasm-compiler`, Boa pin and Wasmtime version are those of the release.
- **Afterwards:** one night of each target (80 processor hours) after a change of `preck/js/src/boa/wasm` or `preck/wasm-compiler` and after a move of the Boa pin or of Wasmtime, and once a month otherwise, with the merge of Servo. A patch release for a fault of Wasmtime does not wait for it.

A night whose coverage (`cov:` in the log) has not grown for several hours says that the harness is what to work on, not more time.

On the build machine of December 2026 a worker of `bridge` tries 3 to 6 inputs a second (each compiles two modules and makes two realms under the sanitizer), a worker of `module` about 200.

## The rest of what the engine brings

A recommendation, as issue #2122 asks. Lines of Boa at the pin of 27 December 2026 that begin an `unsafe` block, function or `impl`: `boa_engine` 346, `boa_gc` 231, `boa_string` 98, `boa_interner` 23. Every page's script runs on this, with `WebAssembly` on or off, so it matters more than the bridge. In this order:

1. **Run Boa's own targets.** The fork has `tests/fuzz` (`vm-implied`, `bytecompiler-implied`, `parser-idempotency`). Run `vm-implied` with AddressSanitizer on the same schedule as above. Its programs are made from syntax trees and reach few built-ins.
2. **A target for the collector.** Script that makes and drops cycles, `WeakRef`, `FinalizationRegistry` and `WeakMap`, with a collection at chosen points, under AddressSanitizer. A fault of the collector is the kind that the targets above find only by chance.
3. **A target for buffers and typed arrays** that are resized, detached and transferred while built-ins run script. Our fork's own changes (`PRECK.md`), foreign buffers among them, come first: nobody else tries them.
4. **Miri over the unit tests of `boa_string` and `boa_gc`.** It is no fuzzer and needs no corpus, and it reports undefined behaviour that a sanitizer does not see.
5. **Wasmtime and Pulley: no targets of our own.** Wasmtime fuzzes itself, and its generator of settings can choose Pulley, but Pulley is still tier 2 for want of fuzzing ([decision 0003](../../decisions/0003-boa-and-wasmtime.md)). What we add there is what `bridge` reaches; the content processes and their lockdown are the defence.

## Runs

| Date | Commit | Target | Processor hours | Result |
| --- | --- | --- | --- | --- |
| 28 December 2026 | `167508ef8` | `bridge` | 17.2 | exit 0, no finding |
| 28 December 2026 | `167508ef8` | `module` | 27.5 | exit 0, no finding |
| 28 December 2026 | `327027900` | `bridge` | 25.6 | exit 0, no finding |
| 28 December 2026 | `327027900` | `module` | 34.9 | exit 0, no finding |
| 29 December 2026, night | `799df7927` | `bridge` | 27.5 | exit 0, no finding |
| 29 December 2026, night | `799df7927` | `module` | 38.0 | exit 0, no finding |
| 29 December 2026 | `799df7927` | `bridge` | 29.3 | exit 0, no finding |
| 29 December 2026 | `799df7927` | `module` | 37.6 | exit 0, no finding |
| 30 December 2026 | `dd8d85c8bb3` | `bridge` | not counted | Loading the kept inputs took the whole of the first piece; the second did not run to its end |
| 30 December 2026 | `dd8d85c8bb3` | `module` | 6.2 | exit 0, no finding; a second piece did not run to its end and is not counted |
| 30 December 2026 | `717faf53b0b` | `module` | 9.2 | exit 0, no finding |
| 30 to 31 December 2026 | `f14ae9b4c0e` | `module` | 53.8 | exit 0, no finding |
| 30 to 31 December 2026 | `f14ae9b4c0e` | `bridge` | 51.3 | exit 0, no finding |
| 31 December 2026 | `f14ae9b4c0e` | `bridge` | not counted | exit 1: one worker stopped at the 60 s limit for one input. A cost of the fuzz build; no crash and no memory report |
| 31 December 2026 | `c8088515f21` | `bridge` | 32.8 | exit 0, no finding |
| 31 December 2026 to 1 January 2027 | `7b9ebd4ba4a` | `bridge` | 22.7 | exit 0, no finding |

Counted in all: `bridge` 206.5 hours, `module` 207.2 hours.

How these runs were made and counted:

- Each row is one or more pieces, each a call of `run.sh` with 6 workers at low priority on a shared machine. The corpus was kept from piece to piece.
- Processor hours are the workers' time after loading the kept inputs. In every counted piece each worker's `DONE` is above its `INITED`.
- libFuzzer writes an input that takes over 10 s as a `slow-unit` file, and `run.sh` takes any file in `artifacts` for a finding. A wrapper moved these files aside while the run went, so they did not change the exit code. Not all of them were timed alone; for those looked into, the time was the cost of the fuzz build.
- Loading grew with the corpus of `bridge`, to more than 3 hours for each worker in the last runs. Shrink the corpus (libFuzzer `-merge=1`) before the next long run.
- The runs were made on several commits of `dev` and several Boa pins. For a release, the rule above on the tree still has to be checked.
