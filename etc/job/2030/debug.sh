#!/usr/bin/env bash

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Issue 2030. Part 1: the fork's Clippy again. Part 2: a profile of a DOM read in a debug build, and the glue optimised.
# Part 3: the DOM crate optimised too. Each with the build time. Not for merging. RESULT lines are the outcome.
set -o nounset
set -o pipefail
fork=2ea0ee1497fb74da0027781352835f9430bcb243
out="${JOB_RESULTS}"
here="${PWD}/etc/job/2030"
RUSTUP_TOOLCHAIN=$(grep "^channel" rust-toolchain.toml | cut -d '"' -f 2)
export RUSTUP_TOOLCHAIN
say() { echo "RESULT $* (${SECONDS} s)"; }

step() { # name, command
    local name="$1"
    shift
    if "$@" >"${out}/${name}.log" 2>&1; then
        say "${name} ok"
    else
        say "${name} FAILED"
        grep -E -A6 '^error|panicked|FAILED|failed' "${out}/${name}.log" | head -60
    fi
}

part_1() {
    git clone -q https://github.com/Preckster/boa.git "${RUNNER_TEMP}/fork" && cd "${RUNNER_TEMP}/fork" &&
        git checkout -q "${fork}" && : >rustfmt.toml || exit 1
    local features=annex-b,float16,xsum,intl_bundled
    step fork-fmt cargo fmt -p boa_engine --check
    step fork-clippy cargo clippy -p boa_engine --features "${features}" --all-targets -- -D warnings
    step fork-host-tests cargo test -p boa_engine --features "${features}" --test host_objects
    grep -E '^test result' "${out}/fork-host-tests.log"
}

measure() { # name
    local run
    for run in 1 2 3; do
        timeout 600 target/debug/servoshell --headless --exit "file://${here}/cost.html" >"${out}/cost-$1-${run}.txt" 2>&1
        grep -a -o 'COST .*' "${out}/cost-$1-${run}.txt" | sed "s/^/RESULT $1 run ${run} /"
    done
}

pages() { # name
    ./mach test-wpt --processes 1 --log-raw "${out}/pages-$1.raw" \
        /dom/nodes/NodeList-static-length-getter-tampered-{1,2,3,indexOf-1,indexOf-2,indexOf-3}.html \
        >"${out}/pages-$1.txt" 2>&1
    python3 "${here}/times.py" "${out}/pages-$1.raw" | sed "s/^/RESULT pages $1 /"
}

rebuild() { # name: the glue, the DOM and the program again, without the cache of compiled crates
    touch components/script_bindings/lib.rs components/script/lib.rs
    local began=${SECONDS}
    RUSTC_WRAPPER='' /usr/bin/time -v ./mach build --locked --features boa >"${out}/build-$1.log" 2>&1
    say "build $1 exit $? took $((SECONDS - began)) s, largest process $(grep -o 'Maximum resident.*' "${out}/build-$1.log")"
    ls -l target/debug/servoshell | sed "s/^/RESULT $1 /"
    df -h / | tail -n 1
    tail -n 3 "${out}/build-$1.log"
}

setting() { # crate, level
    python3 - "$1" "$2" <<'PYTHON'
import pathlib
import sys

crate, level = sys.argv[1:]
path = pathlib.Path("Cargo.toml")
text = path.read_text()
header = f"[profile.dev.package.{crate}]\n"
if header in text:
    before, after = text.split(header)
    if after.startswith("opt-level"):
        after = after.split("\n", 1)[1]
    text = before + header + f"opt-level = {level}\n" + after
else:
    script = "[profile.dev.package.servo-script]\n"
    text = text.replace(script, f"{header}opt-level = {level}\n\n{script}")
path.write_text(text)
PYTHON
}

first() {
    # Without "-D warnings": on Boa the DOM crates still have unused imports, and the checks build it without too.
    step first-build ./mach build --locked --features boa
    if ! [ -x target/debug/servoshell ]; then
        say "no program"
        exit 1
    fi
    sudo apt-get install -y -q time "linux-tools-$(uname -r)" >"${out}/apt.log" 2>&1
}

part_2() {
    first
    step window-proxy-pages python3 tests/boa/window-proxy/run.py target/debug/servoshell circles.html prototypes.html named.html index.html
    grep -hE 'FAIL|DONE' "${out}/window-proxy-pages.log" | head -20
    measure before
    # The machine has no counters of the processor, so the clock of the system is the event.
    sudo sysctl -w kernel.perf_event_paranoid=-1 kernel.kptr_restrict=0
    timeout 600 perf record -e cpu-clock -F 499 -g -o "${RUNNER_TEMP}/perf.data" \
        target/debug/servoshell --headless --exit "file://${here}/turn.html" >"${out}/perf-run.txt" 2>&1
    say "perf exit $?"
    grep -a -o 'COST .*' "${out}/perf-run.txt"
    timeout 1200 perf report -i "${RUNNER_TEMP}/perf.data" --no-children -g none --percent-limit 0.05 --stdio \
        2>"${out}/perf-self.err" >"${out}/perf-self.txt"
    timeout 1200 perf report -i "${RUNNER_TEMP}/perf.data" --children -g none --percent-limit 0.5 --stdio \
        2>"${out}/perf-children.err" >"${out}/perf-children.txt"
    grep -v '^#' "${out}/perf-self.txt" | cut -c1-230 | head -70
    say profile
    pages before
    rebuild before
    setting servo-script-bindings 3
    rebuild bindings-3
    measure bindings-3
    pages bindings-3
}

part_3() {
    first
    rebuild before
    setting servo-script-bindings 3
    setting servo-script 1
    rebuild script-1
    measure script-1
    pages script-1
    setting servo-script 2
    rebuild script-2
    measure script-2
    pages script-2
    git diff Cargo.toml
}

"part_${JOB_PART}"
say end
