#!/usr/bin/env bash

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Runs one fuzz target of js::wasm (docs/design/boa-swap/fuzzing.md), from anywhere in a
# checkout, on Linux:
#
#     bash preck/js/fuzz/run.sh bridge|module SECONDS WORKERS OUT
#
# OUT keeps the inputs (OUT/corpus) from one run to the next, the findings (OUT/artifacts) and
# the logs. Exit 0: the time ran out with no finding. A finding stops the run, and it and the
# log are not to be shown to anyone before the fault is mended.

set -o errexit
set -o nounset
set -o pipefail

target=$1
seconds=$2
workers=$3
mkdir -p "$4"
out=$(cd "$4" && pwd)
fuzz=$(cd "$(dirname "$0")" && pwd)
root=$(cd "${fuzz}/../../.." && pwd)

command -v cargo-fuzz >/dev/null || cargo install cargo-fuzz --version 0.13.2 --locked
# The browser's Boa, if its pin has moved since this file was last written.
rev=$(sed -n 's/^boa_engine = .*rev = "\([0-9a-f]*\)".*/\1/p' "${root}/Cargo.toml")
sed -i "s/rev = \"[0-9a-f]*\"/rev = \"${rev}\"/" "${fuzz}/Cargo.toml"
# The browser's versions. Cargo drops from the copy what the targets do not use.
cp "${root}/Cargo.lock" "${fuzz}/Cargo.lock"
# The sanitizers are features of the unstable compiler, which this asks of the pinned one.
export RUSTC_BOOTSTRAP=1

corpus="${out}/corpus/${target}"
artifacts="${out}/artifacts/${target}"
mkdir -p "${corpus}" "${artifacts}" "${out}/logs/${target}"
WASM_FUZZ_SEEDS="${out}/corpus" cargo test --manifest-path "${root}/Cargo.toml" \
    -p preck-js --no-default-features --features boa --test wasm_fuzz -- --ignored write_seeds

cd "${fuzz}"
# `-O` leaves the assertions to the profiles in Cargo.toml.
cargo fuzz build --fuzz-dir . -O "${target}"
# A worker writes its log into the directory it starts in.
program=$(find "${fuzz}/target" -type f -name "${target}" -path '*/release/*' | head -n 1)
cd "${out}/logs/${target}"
# Leaks are not looked for: the engine and the process keep what they make once. What a realm
# does not give back, the target `bridge` checks itself.
ASAN_OPTIONS=detect_leaks=0:allocator_may_return_null=1 "${program}" "${corpus}" \
    -jobs="${workers}" -workers="${workers}" -max_total_time="${seconds}" -max_len=4096 \
    -timeout=60 -rss_limit_mb=4096 -artifact_prefix="${artifacts}/" >"${out}/logs/${target}.log" 2>&1 || true
if [[ -n "$(ls -A "${artifacts}")" ]]; then
    echo "findings in ${artifacts}"
    exit 1
fi
grep -h -E 'stat::|DONE|cov:' ./fuzz-*.log | tail -n 5
