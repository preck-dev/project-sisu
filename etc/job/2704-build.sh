#!/usr/bin/env bash
# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Issue 2704: builds servoshell (Boa) and preck-headless with optimisation, keeps the programs, then
# takes the measuring scripts from the branch job/2704-tools and runs them.
set -o errexit -o nounset -o pipefail
export CARGO_PROFILE_RELEASE_LTO=off CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16
bin="$JOB_RESULTS/bin"
mkdir -p "$bin"
./mach build --release --locked
cp target/release/servoshell target/release/preck-wasm-compiler "$bin/"
./mach build --release --locked -p preck-headless || test -x target/release/preck-headless
cp target/release/preck-headless "$bin/"
strip "$bin"/* || true
ls -la "$bin"
for _ in $(seq 90); do
    if git fetch --quiet --depth 1 origin job/2704-tools; then
        mkdir -p "$RUNNER_TEMP/tools"
        git archive FETCH_HEAD docs/measurements etc/job | tar -x -C "$RUNNER_TEMP/tools"
        break
    fi
    sleep 60
done
BIN="$bin" bash "$RUNNER_TEMP/tools/etc/job/2704-visits.sh"
