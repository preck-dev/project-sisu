<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Tests of `preck-wasm-requests`

The `cargo test` steps of this crate in the two build workflows, one row for each command, in alphabetical order of the command. The rules of these tables: [Tests of each crate](../../checks.md#tests-of-each-crate).

| Command | Runs on | What it is |
| --- | --- | --- |
| `cargo test -p preck-wasm-requests --features service` | Linux and Windows | How a process of the Boa build asks the first process for compilers of WebAssembly (issue #1990). One item for each test file [below](#cargo-test--p-preck-wasm-requests---features-service). |

## `cargo test -p preck-wasm-requests --features service`

- `src/service.rs`: a share is given a second compiler only while no other waits for its first, and the processes of one share have one turn between them (issue #2070).
- `tests/threads.rs` (Windows; it does nothing elsewhere): the service ends a compiler that has more threads than it may have, and leaves one with a few (issue #2124). The test program is itself the compiler.
