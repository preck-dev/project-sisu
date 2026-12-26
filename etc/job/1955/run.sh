#!/usr/bin/env bash

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Issue 1955: where the time of two web platform tests goes in a debug build. Part 1: on Boa as it is, then with the
# generated glue optimised. Part 2: on Boa with the DOM crate optimised too. Part 3: on SpiderMonkey.
# Not for merging. RESULT lines are the outcome.
set -o nounset
set -o pipefail
out="${JOB_RESULTS}"
here="${PWD}/etc/job/1955"
reuse=/html/browsers/the-window-object/window-reuse-in-nested-browsing-contexts.tentative.html
template=/html/semantics/scripting-1/the-template-element/template-for/template-for-complexity.html
say() { echo "RESULT $* (${SECONDS} s)"; }

build() { # name, arguments of mach build
    local name="$1" began=${SECONDS}
    shift
    ./mach build --locked "$@" >"${out}/build-${name}.log" 2>&1
    local status=$?
    say "build ${name} exit ${status}, $((SECONDS - began)) s"
    if [ "${status}" != 0 ]; then
        grep -E -A8 '^error' "${out}/build-${name}.log" | head -40
        exit 1
    fi
}

setting() { # crate, level: the crate's opt-level in a debug build
    python3 - "$1" "$2" <<'PYTHON'
import pathlib
import sys

crate, level = sys.argv[1:]
path = pathlib.Path("Cargo.toml")
text = path.read_text()
header = f"[profile.dev.package.{crate}]\n"
script = "[profile.dev.package.servo-script]\n"
if header in text:
    text = text.replace(header, f"{header}opt-level = {level}\n")
else:
    text = text.replace(script, f"{header}opt-level = {level}\n\n{script}")
path.write_text(text)
PYTHON
    git diff Cargo.toml | grep '^[+-]'
}

pages() { # name: each test alone, three times, with the usual limit of time, then once with a long one
    local run
    for run in 1 2 3 long; do
        local more=()
        if [ "${run}" = long ]; then more=(--timeout-multiplier 12); fi
        ./mach test-wpt --processes 1 "${more[@]}" --log-raw "${out}/pages-$1-${run}.raw" "${reuse}" "${template}" \
            >"${out}/pages-$1-${run}.txt" 2>&1
        python3 "${here}/times.py" "${out}/pages-$1-${run}.raw" | sed "s/^/RESULT pages $1 ${run} /"
    done
}

steps() { # name
    timeout 900 target/debug/servoshell --headless --exit "file://${here}/parts.html" >"${out}/steps-$1.txt" 2>&1
    say "steps $1 exit $?"
    grep -a -o 'COST .*' "${out}/steps-$1.txt" | sed "s/^/RESULT $1 /"
}

profile() { # name, test, short name of the test
    local data="${RUNNER_TEMP}/perf-$1-$3.data" log="${out}/perf-$1-$3"
    # The machine has no counters of the processor, so the clock of the system is the event. The whole machine is
    # recorded, because the runner starts the browser itself.
    sudo perf record -a -e cpu-clock -F 199 --call-graph dwarf,16384 -o "${data}" -- \
        sudo -E -u "$(id -un)" env "PATH=${PATH}" "HOME=${HOME}" \
        ./mach test-wpt --processes 1 --timeout-multiplier 12 "$2" >"${log}-run.txt" 2>&1
    say "perf $1 $3 exit $?"
    sudo chown "$(id -un)" "${data}"
    ls -l "${data}"
    timeout 300 perf report -i "${data}" --no-children --no-inline -g none --sort comm --stdio \
        2>/dev/null | grep -v '^#' | grep -v '^$' | head -12
    timeout 1500 perf report -i "${data}" --no-children --no-inline -g none --sort comm,symbol --percent-limit 0.05 \
        --stdio 2>"${log}-self.err" >"${log}-self.txt"
    say "self exit $?"
    timeout 1500 perf report -i "${data}" --children --no-inline -g none --sort comm,symbol --percent-limit 0.3 \
        --stdio 2>"${log}-children.err" >"${log}-children.txt"
    say "children exit $?"
    grep -v '^#' "${log}-self.txt" | cut -c1-200 | head -45
    rm -f "${data}"
}

tools() {
    sudo apt-get install -y -q "linux-tools-$(uname -r)" >"${out}/apt.log" 2>&1
    sudo sysctl -w kernel.perf_event_paranoid=-1 kernel.kptr_restrict=0
}

measure() { # name
    steps "$1"
    pages "$1"
    profile "$1" "${reuse}" reuse
    profile "$1" "${template}" template
}

tools
case "${JOB_PART}" in
1)
    build boa --features boa
    measure boa
    setting servo-script-bindings 3
    build glue-3 --features boa
    measure glue-3
    ;;
2)
    setting servo-script-bindings 3
    setting servo-script 1
    build script-1 --features boa
    measure script-1
    ;;
3)
    build spidermonkey
    measure spidermonkey
    ;;
esac
say end
