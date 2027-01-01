#!/usr/bin/env bash

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Issue #2694: rounds of the page test animating_page on a busy machine, then two mutants that
# make the time grow with the square of the number of animations. Four parts, each with its own
# engine or mode: 1 and 2 SpiderMonkey with content processes under the lockdown, 3 SpiderMonkey
# in one process, 4 the default engine in one process.

set -o nounset
set -o pipefail

out="${JOB_RESULTS}"
features=()
case "${JOB_PART}" in
1 | 2) features=(--no-default-features --features window,spidermonkey)
    export PRECK_SHELL_TEST_MULTIPROCESS=1 PRECK_SHELL_TEST_SANDBOX=1 ;;
3) features=(--no-default-features --features window,spidermonkey) ;;
4) ;;
esac

build() {
    cargo build --locked -p preck-shell "${features[@]}" &&
        cargo test --locked -p preck-shell "${features[@]}" --test animating_page --no-run
}
run() {
    timeout --kill-after=30s 15m \
        cargo test --locked -p preck-shell "${features[@]}" --test animating_page -- --nocapture
}

build || exit 1
cargo build --locked --manifest-path preck/wasm-compiler/Cargo.toml --features compile || exit 1

# Busy: as many loops as there are processors, beside the test.
loops=()
for _ in $(seq "$(nproc)"); do
    (while :; do :; done) &
    loops+=("$!")
done
trap 'kill "${loops[@]}" 2> /dev/null' EXIT

{
    echo "## Part ${JOB_PART}: $(nproc) processors, ${#loops[@]} busy loops"
    echo
} > "${out}/summary.md"

passed=0
failed=0
for round in $(seq 13); do
    log="${out}/round-${round}.log"
    started="${SECONDS}"
    if run > "${log}" 2>&1; then
        passed=$((passed + 1))
        result=passed
    else
        failed=$((failed + 1))
        result=FAILED
    fi
    echo "- round ${round}: ${result}, $((SECONDS - started)) s, load $(cut -d' ' -f1 /proc/loadavg)" >> "${out}/summary.md"
    grep -E "^(FAIL|again)|(seek one|seek all|ten frames):" "${log}" | sed 's/^/    /' >> "${out}/summary.md"
    echo "round ${round}: ${result}"
done
echo "Rounds: ${passed} passed, ${failed} failed." >> "${out}/summary.md"

# The mutants: each must fail the test in a line about the time.
survived=0
mutant=
case "${JOB_PART}" in
1) mutant=mutant-note-change ;;
2) mutant=mutant-apply ;;
3) mutant=mutant-note-change ;;
4) mutant=mutant-apply ;;
esac
git apply "etc/job/2694/${mutant}.patch" || exit 1
build || exit 1
log="${out}/${mutant}.log"
if run > "${log}" 2>&1; then
    survived=1
    echo "${mutant}: SURVIVED" >> "${out}/summary.md"
elif grep -qE "^FAIL (seek one|seek all|ten frames):" "${log}"; then
    echo "${mutant}: caught" >> "${out}/summary.md"
else
    survived=1
    echo "${mutant}: the test failed, but not for the time" >> "${out}/summary.md"
fi
grep -E "^(FAIL|again)|(seek one|seek all|ten frames):" "${log}" | sed 's/^/    /' >> "${out}/summary.md"
cat "${out}/summary.md"

[ "${failed}" -eq 0 ] && [ "${survived}" -eq 0 ]
