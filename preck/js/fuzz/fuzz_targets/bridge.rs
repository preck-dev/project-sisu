// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Host calls in both directions and the conversions of the JavaScript API. The harness is
//! `preck/js/tests/wasm_fuzz/bridge.rs`. With `WASM_FUZZ_SHOW`, the script of each input is
//! written out: to read a finding by.

#![no_main]

#[path = "../../tests/wasm_fuzz/bridge.rs"]
mod bridge;
#[path = "../../tests/wasm_fuzz/bytes.rs"]
mod bytes;
#[path = "../../tests/wasm_common/mod.rs"]
mod wasm_common;

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    if std::env::var_os("WASM_FUZZ_SHOW").is_some() {
        eprintln!("{}", bridge::script(data));
    }
    bridge::run(data);
});
