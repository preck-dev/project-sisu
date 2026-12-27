#!/usr/bin/env bash

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# The two WebGL tests that end as `CRASH` on Boa (issue #2046), each alone, with times and a profile, as a job by hand
# in 4 parts: SpiderMonkey's and Boa's build, each as a debug and as a release build.
set -o errexit
set -o nounset
set -o pipefail

case "${JOB_PART}" in
    1) name=sm-debug features=() build=() ;;
    2) name=boa-debug features=(--features boa) build=() ;;
    3) name=sm-release features=() build=(--release) ;;
    4) name=boa-release features=(--features boa) build=(--release) ;;
    *) echo "4 parts are needed" && exit 2 ;;
esac

sudo apt-get install -y "linux-tools-$(uname -r)" >/dev/null
sudo sysctl -q kernel.perf_event_paranoid=-1 kernel.kptr_restrict=0

./mach build --locked "${build[@]}" "${features[@]}"
echo "built: ${SECONDS} s since the start"

summary="${JOB_RESULTS}/summary.md"
echo "## ${name}" >"${summary}"

# run <label> <test> <timeout multiplier> [command to run it under]
run() {
    local label="$1" test="$2" multiplier="$3"
    shift 3
    local log="${JOB_RESULTS}/${label}.log"
    "$@" ./mach test-wpt "${build[@]}" --processes 1 --timeout-multiplier "${multiplier}" --log-raw "${log}" \
        "tests/wpt/webgl/tests/${test}" >"${JOB_RESULTS}/${label}.txt" 2>&1 || true
    python3 - "${log}" "${label}" <<'EOF' | tee -a "${summary}"
import json, sys
start = {}
for line in open(sys.argv[1]):
    entry = json.loads(line)
    if entry["action"] == "test_start":
        start[entry["test"]] = entry["time"]
    elif entry["action"] == "test_end":
        passed = entry.get("status")
        print(f"- {sys.argv[2]}: {passed} after {(entry['time'] - start[entry['test']]) / 1000:.1f} s")
EOF
}

for test in conformance/rendering/multisample-corruption.html conformance2/rendering/vertex-id-large-count.html; do
    short=$(basename "${test}" .html)
    run "${name}-${short}-limit" "${test}" 1
    run "${name}-${short}-long-1" "${test}" 30
    run "${name}-${short}-long-2" "${test}" 30
    data="${RUNNER_TEMP:-/tmp}/${short}.perf"
    run "${name}-${short}-perf" "${test}" 30 sudo -E perf record -a -F 199 -o "${data}" --
    sudo perf script -i "${data}" -F comm,ip,sym,dso 2>/dev/null |
        python3 docs/design/boa-swap/measure/webgl_crash_profile.py "${name} ${short}" | tee -a "${summary}"
    sudo rm "${data}"
done
