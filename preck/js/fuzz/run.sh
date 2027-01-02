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
# the logs of the last run. SECONDS includes the time it takes to load the kept inputs.
#
# Exit 0: every worker ran to the end of its time, with no finding.
# Exit 1 after "findings in": there is a finding. It stops only the worker that made it; the
# others go on until the time is over, so such a run does not count its full hours. The finding
# and the logs are not to be shown to anyone before the fault is mended.
# Anything else: the run did not run to its end (or did not start), and does not count.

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
# The logs of an earlier run would pass for those of this one.
rm -f "${out}/logs/${target}"/fuzz-*.log "${out}/logs/${target}.log"
WASM_FUZZ_SEEDS="${out}/corpus" cargo test --manifest-path "${root}/Cargo.toml" \
    -p preck-js --no-default-features --features boa --test wasm_fuzz -- --ignored write_seeds

cd "${fuzz}"
# `-O` leaves the assertions to the profiles in Cargo.toml.
# Pulley with its tail loop, as in the optimised builds of the browser (`mach` sets the same, issue #2677).
RUSTFLAGS="${RUSTFLAGS:-} --cfg=pulley_assume_llvm_makes_tail_calls" cargo fuzz build --fuzz-dir . -O "${target}"
# A worker writes its log into the directory it starts in.
program=$(find "${fuzz}/target" -type f -name "${target}" -path '*/release/*' | head -n 1) || program=""
if [[ -z "${program}" ]]; then
    echo "did not run to the end: no program ${target} under ${fuzz}/target"
    exit 2
fi
cd "${out}/logs/${target}"
# Leaks are not looked for: the engine and the process keep what they make once. What a realm
# does not give back, the target `bridge` checks itself.
status=0
ASAN_OPTIONS=detect_leaks=0:allocator_may_return_null=1 "${program}" "${corpus}" \
    -jobs="${workers}" -workers="${workers}" -max_total_time="${seconds}" -max_len=4096 \
    -timeout=60 -rss_limit_mb=4096 -artifact_prefix="${artifacts}/" >"${out}/logs/${target}.log" 2>&1 ||
    status=$?
if [[ -n "$(ls -A "${artifacts}")" ]]; then
    echo "findings in ${artifacts}"
    exit 1
fi
# A process that the system kills, for want of memory for one, leaves no artifact.
if [[ "${status}" -ne 0 ]]; then
    echo "did not run to the end: the fuzzer exited ${status}; see ${out}/logs"
    exit 2
fi
for ((i = 0; i < workers; i++)); do
    if ! grep -q -E '^#[0-9]+[[:space:]]+DONE ' "fuzz-${i}.log" 2>/dev/null; then
        echo "did not run to the end: no DONE line in ${out}/logs/${target}/fuzz-${i}.log"
        exit 2
    fi
done
grep -h -E 'stat::|DONE|cov:' ./fuzz-*.log | tail -n 5
