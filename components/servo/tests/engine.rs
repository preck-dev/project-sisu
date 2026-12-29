// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The one program of the engine's tests (issue #2318). Each file of `tests/` is a module of it:
//! `../build.rs` finds them, so a new file needs no line here and no `mod common;` of its own
//! (it says `use crate::common::..;`). A program for each file linked the whole engine again each
//! time, about 1.1 GiB of disk for each.
//!
//! Run the tests with `./mach test-unit`, which uses `nextest`: it starts this program once for
//! each test, so every test still has a process of its own, with its own preferences and options.
//! `cargo test` would run them in threads of one process, where the engine cannot be started twice.
//! Tests whose content processes are this program again are in `multiprocess.rs`.

mod common;

// `mod engine { .. }`, written by `../build.rs`.
include!(concat!(env!("OUT_DIR"), "/engine_files.rs"));
