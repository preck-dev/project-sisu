<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Tests of `preck-wasm-compiler`

The `cargo test` steps of this crate in the two build workflows, one row for each command, in alphabetical order of the command. The rules of these tables: [Tests of each crate](../../checks.md#tests-of-each-crate).

| Command | Runs on | What it is |
| --- | --- | --- |
| `cargo test -p preck-wasm-compiler --features compile` | Linux and Windows | The process that compiles one WebAssembly module of the Boa build (issue #1990). One item for each test file [below](#cargo-test--p-preck-wasm-compiler---features-compile). |

## `cargo test -p preck-wasm-compiler --features compile`

- `src/`: what the asker checks before it loads what came back: that it is the code of the bytes that were sent, for the same settings of the engine, with the module's imports and exports, and not too large.
- `tests/process.rs` (Linux and Windows): the compiler's program, started as the first process starts it: a module is compiled and loaded; a compile over the limit of memory or of processor time ends the compiler; an honest compiler stays within its limit of threads; no compiler is started without its lockdown; on Linux it is not dumpable and has its limits. The test of every slow or large shape of module (`tests/shapes/`) is ignored here: it takes too long in a release build. The workflow `Release checks` runs it in a release build on Linux and Windows for a release pull request ([releasing.md](../../releasing.md), step 18).
