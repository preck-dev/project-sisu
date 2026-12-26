#!/bin/sh
# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
F="--no-default-features --features boa"
cargo test --locked -p preck-js $F --no-fail-fast --lib --test wasm_exceptions --test wasm_bridge \
    --test wasm_memory --test wasm_limits --test no_new_machine_code 2>&1
echo "TEST EXIT $?"
cargo clippy --locked --all-targets -p preck-js $F -- --deny warnings 2>&1
echo "CLIPPY EXIT $?"
