#!/bin/sh
# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
#
# Temporary job of #1952; not part of the pull request. Part 1: tests and mutants.
# Part 2: the web platform tests.
out="${JOB_RESULTS:-/tmp}"
: > "$out/status"
step() {
    name=$1
    shift
    "$@" > "$out/$name.log" 2>&1
    echo "$name $?" >> "$out/status"
}
boa="--no-default-features --features boa"
if [ "${JOB_PART:-1}" = 1 ]; then
    step lock cargo metadata --locked --format-version 1
    step unit cargo test --locked -p preck-js $boa --lib wasm
    step all cargo test --locked -p preck-js $boa --test wasm_memory --test wasm_bridge --test wasm_limits --no-fail-fast
    step stress cargo test --locked -p preck-js --no-default-features --features boa,gc-stress --test wasm_memory --test wasm_bridge --no-fail-fast
    step clippy cargo clippy --locked -p preck-js --all-targets $boa -- -D warnings

    # Each mutant must fail its test.
    file=preck/js/src/boa/wasm/bridge/objects.rs
    cp $file "$out/objects.orig"
    mutant() {
        name=$1
        sed -i "$2" $file
        cmp -s $file "$out/objects.orig" && echo "$name did not apply" >> "$out/status"
        step "mutant-$name" cargo test --locked -p preck-js $boa --test wasm_memory --no-fail-fast
        cp "$out/objects.orig" $file
        touch $file
    }
    mutant length '/unsafe { object.set_foreign_len(length, &buffer.key) }/,+1d'
    mutant maximum 's/maximum.ok_or_else(|| type_error("the memory has no maximum"))? \* PAGE/maximum.unwrap_or(1) * PAGE/'
    mutant shrink 's/if length < size || length % PAGE != 0 {/if length % PAGE != 0 \&\& length > size {/'
    mutant kind 's/resizable.is_none_or(|wanted| wanted == is_resizable)/resizable.is_none_or(|_| is_resizable || !is_resizable)/'
    rm "$out/objects.orig"

    # The fork at the pinned commit, by its own rules (no rustfmt.toml of ours above it).
    fork=$(mktemp -d)
    rev=$(sed -n 's/^boa_engine = .*rev = "\([0-9a-f]*\)".*/\1/p' Cargo.toml)
    git clone -q --filter=blob:none https://github.com/Preckster/boa "$fork" && git -C "$fork" checkout -q "$rev"
    here=$PWD
    cd "$fork" || exit 1
    step fork-fmt cargo fmt --all -- --check
    step fork-tests cargo test -p boa_engine --test foreign_buffer --test resizable_foreign_buffer
    step fork-unit cargo test -p boa_engine --lib array_buffer
    step fork-clippy cargo clippy -p boa_engine --all-targets -- -D warnings
    file=core/engine/src/builtins/array_buffer/mod.rs
    sed -i 's/resize(&key, new_byte_length, context)?;/let _ = (resize, key);/' $file
    step fork-mutant-host cargo test -p boa_engine --test resizable_foreign_buffer
    git checkout -q $file
    cd "$here" || exit 1
else
    step build-boa ./mach build --features boa
    step wpt-boa ./mach test-wpt --processes 8 --log-raw "$out/boa.raw" --pref dom_webassembly_boa_enabled=true wasm/jsapi/memory wasm/jsapi/table wasm/jsapi/global
fi
cat "$out/status"
grep -h "^test result\|FAILED\|panicked\|^error\|TEST-UNEXPECTED\|^Ran \|Expected results\|Unexpected\|subtests" "$out"/*.log
