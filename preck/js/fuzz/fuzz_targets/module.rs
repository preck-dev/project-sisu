// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A page's module and the checks of a compiler's reply before it is loaded. The harness is
//! `preck/js/tests/wasm_fuzz/module.rs`.

#![no_main]

#[path = "../../tests/wasm_fuzz/bytes.rs"]
mod bytes;
#[path = "../../tests/wasm_fuzz/module.rs"]
mod module;
#[path = "../../tests/wasm_common/mod.rs"]
mod wasm_common;

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    module::run(data);
});
