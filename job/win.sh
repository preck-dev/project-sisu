#!/usr/bin/env bash
# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Windows: servoshell with the Rust media stack, and the sound page in content processes, with and
# without --sandbox. The machine may have no sound device: the clock has to run all the same.
export OUT="${OUT:-${JOB_RESULTS:?}}"
say() { echo "$*" | tee -a "${OUT}/summary.md"; }

python mach build --media-stack rust >"${OUT}/build.txt" 2>&1
say "servoshell build: $?"
grep -E '^(error|warning)' -A9 "${OUT}/build.txt" | head -60 | tee -a "${OUT}/summary.md"

cargo test --locked -p servo-media-rust >"${OUT}/test.txt" 2>&1
say "backend tests: $?"
grep -E '^test result|FAILED|panicked' -A3 "${OUT}/test.txt" | head -40 >>"${OUT}/summary.md"

site="$(mktemp -d)"
cp job/page.html tests/wpt/tests/media/sound_5.mp3 tests/wpt/tests/media/sound_5.oga tests/wpt/tests/webcodecs/sfx.flac "${site}/"
url="file:///$(cygpath -m "${site}")/page.html"
export RUST_LOG=warn
n=0
for mode in "--multiprocess" "--multiprocess --sandbox"; do
    n=$((n + 1))
    # shellcheck disable=SC2086
    timeout 120 target/debug/servoshell.exe --headless ${mode} "${url}" >"${OUT}/page${n}.txt" 2>&1 &
    browser=$!
    while kill -0 "${browser}" 2>/dev/null; do
        grep -q 'PAGE done' "${OUT}/page${n}.txt" && break
        sleep 0.5
    done
    kill "${browser}" 2>/dev/null
    wait "${browser}" 2>/dev/null
    say "page ${mode}: sound device gone $(grep -c 'sound device is gone' "${OUT}/page${n}.txt") times"
    say '```'
    grep -E 'PAGE|panic|sound|lockdown.*refused' "${OUT}/page${n}.txt" | head -40 >>"${OUT}/summary.md"
    say '```'
done
cat "${OUT}/summary.md"
