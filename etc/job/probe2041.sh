#!/usr/bin/env bash
# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Probe for issue #2041: does the import-maps test stand still, how often, and where.
# Part 1: the test alone. Part 2: the whole import-maps directory. Parts 3 and 4: the slice of the whole run
# that held it, again and again, in the same order of work. A test that runs for over 15 s gets every
# servoshell's threads dumped with gdb before the runner kills it (timeout multiplier 6).
set -o nounset

sudo apt-get install -y gdb >/dev/null 2>&1 || { sudo apt-get update >/dev/null && sudo apt-get install -y gdb >/dev/null; }
./mach build --locked --features boa || exit 1
echo "built: ${SECONDS} s"

test='/import-maps/data-driven/resolving.html?scopes-exact-vs-prefix.json'
python3 etc/job/watch2041.py "${JOB_RESULTS}" &
watcher=$!
common=(--processes 4 --timeout-multiplier 6 --no-pause-after-test)

run() { # name, arguments of test-wpt
    local name=$1
    shift
    local log="${JOB_RESULTS}/${name}.log"
    echo "${log}" >"${JOB_RESULTS}/current"
    ./mach test-wpt "${common[@]}" "$@" --log-raw "${log}" >"${JOB_RESULTS}/${name}.txt" 2>&1
    python3 etc/job/watch2041.py --count "${log}" | tee -a "${JOB_RESULTS}/summary.md"
    gzip -f "${log}" "${JOB_RESULTS}/${name}.txt"
}

case ${JOB_PART} in
1) run alone --repeat 200 "${test#/}" ;;
2) run directory --repeat 40 import-maps ;;
*)
    for round in 1 2 3 4 5 6 7 8; do
        ((SECONDS > 6600)) && break
        run "slice-${round}" --total-chunks 28 --this-chunk 10 --chunk-type id_hash \
            --exclude-file docs/design/boa-swap/baseline/script-free-reftests.txt
    done
    ;;
esac
kill "${watcher}"
exit 0
