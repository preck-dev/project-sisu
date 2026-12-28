#!/usr/bin/env bash

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Measures what the content processes of a locked-down servoshell ask the kernel for (issue #937,
# docs/design/process-lockdown-linux.md, section 2.8). From the root of a checkout, on Linux, as a
# job by hand (docs/checks.md) with two parts: part 1 builds with SpiderMonkey, part 2 with Boa.
# It runs the smoke test in both logging modes and then directories of web platform tests in the
# mode `unlisted`, until LOCKDOWN_CALLS_MINUTES (default 200) have passed. It writes to
# $JOB_RESULTS:
#
#     smoke-unlisted.tsv, smoke-all.tsv, wpt-unlisted.tsv
#                  one line for each kind of process and call: in how many processes it was made
#     refused.tsv  the calls that the lockdown refused, by name only, in how many processes
#     peaks.txt    the most addresses (VmPeak), memory (VmHWM) and threads of any content process
#     summary.md   what ran, with its exit status
#
# With LOCKDOWN_CALLS_ENFORCED=1 the list is enforced, as for a user: the smoke test runs once with
# --sandbox and once without it (a check that fails in both is not the lockdown's), and the web
# platform tests run in the mode `files`, which enforces the list and writes the files that were not
# let be read. refused.tsv is then what counts, calls and files; the tables of the other logging
# modes stay empty or are not written.
# Enforced, an empty refused.tsv says something only for a run whose content processes were locked
# down, so summary.md gives their number for each smoke run and each directory. For each directory
# it also counts and names the tests that ended with CRASH: a refused call of a thread that blocks
# SIGSYS ends the process without a line in the log. A run that should have locked content processes
# down and did not, and a test that ended with CRASH, are findings: they are listed at the end of
# summary.md, and the script then ends with status 1, after it has written all results.
# LOCKDOWN_CALLS_DIRECTORIES (names under tests/wpt/tests, with spaces between) takes the place of
# the list of directories, and LOCKDOWN_CALLS_DIRECTORY_SECONDS (default 1500) is the most one
# directory may take.

set -o errexit
set -o nounset
set -o pipefail

results=${JOB_RESULTS:?set JOB_RESULTS to a directory for the results}
part=${JOB_PART:-1}
minutes=${LOCKDOWN_CALLS_MINUTES:-200}
enforced=${LOCKDOWN_CALLS_ENFORCED:-}
most=${LOCKDOWN_CALLS_DIRECTORY_SECONDS:-1500}
work=$(mktemp -d)
mkdir -p "${results}"
: > "${work}/findings"
start=$(date +%s)

case "${part}" in
    1) engine=spidermonkey ;;
    2) engine=boa ;;
    *) echo "lockdown_calls: there are two parts, not a part ${part}" >&2; exit 2 ;;
esac
{
    echo "# Calls of content processes: ${engine}"
    echo
    echo "Kernel $(uname -r), $(uname -m)."
    echo
} > "${results}/summary.md"

if [[ ${engine} == boa ]]; then
    ./mach build --features boa --locked
else
    ./mach build --features spidermonkey --locked
fi
./mach build --locked -p preck-headless

# ours PATTERN: the processes that match and run a program of this checkout. Other checkouts of
# the same machine have processes of the same names, which are not ours to count or to end.
ours() {
    local pid
    for pid in $(pgrep -f -- "$1" || true); do
        if [[ $(readlink "/proc/${pid}/exe" 2> /dev/null) == "$(pwd -P)"/target/* ]]; then
            echo "${pid}"
        fi
    done
}

# The peaks of the content processes, five times a second. The samples go to a file that peaks()
# reads: an awk at the end of a pipe may hold its input until the stream ends (mawk does), and
# would have written nothing when it is ended.
: > "${work}/samples"
(
    while true; do
        for pid in $(ours '[-]-content-process'); do
            awk '/^(VmPeak|VmHWM|Threads):/ { print $1, $2 }' "/proc/${pid}/status" \
                >> "${work}/samples" 2> /dev/null || true
        done
        sleep 0.2
    done
) &
sampler=$!

# peaks: the highest value of each of the three so far.
peaks() {
    awk '$2 + 0 > most[$1] + 0 { most[$1] = $2 } END { for (name in most) print name, most[name] }' \
        "${work}/samples" > "${results}/peaks.txt"
}

# calls LOG...: for each kind of process and call, the number of processes that made it.
calls() {
    { grep -ahoE 'preck-lockdown-log: [a-z]+ process [0-9]+: [^"\\]* (is not on the list|was called)' "$@" || true; } |
        sed -E 's#^preck-lockdown-log: ([a-z]+) process ([0-9]+): (.*) (is not on the list|was called)$#\1\t\3\t\2#' |
        sort -u | cut -f1,2 | uniq -c |
        sed -E 's#^ *([0-9]+) (.*)$#\2\t\1#'
}

# locked LOG: says how many content processes logged in LOG that they were locked down.
locked() {
    local count
    count=$({ grep -ahoE 'preck-lockdown: content process [0-9]+: open, socket and exec are refused' "$1" || true; } |
        sort -u | wc -l)
    if ((count == 0)); then
        echo "NO content process was locked down, so this shows nothing"
    else
        echo "content processes locked down: $((count))"
    fi
}

# smoke NAME MODE [FLAG...]: one run of the smoke test, MODE being the logging mode or nothing.
smoke() {
    local name=$1 mode=$2 status=0 note=
    shift 2
    env -u PRECK_LOCKDOWN_LOG ${mode:+PRECK_LOCKDOWN_LOG=${mode}} \
        timeout 1800 target/debug/preck-headless smoke "$@" --timeout 240 \
        > "${work}/${name}.log" 2>&1 || status=$?
    if [[ ${enforced} ]]; then
        note=", $(locked "${work}/${name}.log")"
        if [[ " $* " != *" --sandbox "* && ${note} == *"NO content"* ]]; then
            note=", no content process was locked down, as expected without --sandbox"
        elif [[ ${note} == *"NO content"* ]]; then
            echo "- ${name}: no content process was locked down" >> "${work}/findings"
        fi
    fi
    echo "- ${name}: exit status ${status}${note}" >> "${results}/summary.md"
    grep -aE '^(ok|FAIL) ' "${work}/${name}.log" | sed 's/^/    /' >> "${results}/summary.md" || true
    peaks
}

if [[ ${enforced} ]]; then
    smoke smoke-sandbox files --sandbox
    smoke smoke-without-sandbox ""
else
    for mode in unlisted all; do
        smoke "smoke-${mode}" "${mode}" --sandbox
        calls "${work}/smoke-${mode}.log" > "${results}/smoke-${mode}.tsv"
    done
fi

# The directories that reach furthest into the engine come first: a run that is out of time leaves
# out the last ones, and says so.
directories=(
    dom workers fetch IndexedDB webstorage html/semantics/embedded-content/media-elements wasm/jsapi
    FileAPI encoding xhr webmessaging websockets service-workers css/css-fonts html/canvas/element
    webaudio webgl streams WebCryptoAPI url performance-timeline compression webidl html/browsers
    html/semantics/scripting-1 cookies css/css-grid css/css-flexbox svg
)
if [[ ${LOCKDOWN_CALLS_DIRECTORIES:-} ]]; then
    read -r -a directories <<< "${LOCKDOWN_CALLS_DIRECTORIES}"
fi
logging=unlisted
if [[ ${enforced} ]]; then
    logging=files
fi
for directory in "${directories[@]}"; do
    left=$((minutes * 60 - ($(date +%s) - start)))
    if ((left < 120)); then
        echo "- ${directory}: not run, out of time" >> "${results}/summary.md"
        continue
    fi
    name=${directory//\//-}
    began=$(date +%s)
    status=0
    env -u PRECK_LOCKDOWN_LOG ${logging:+PRECK_LOCKDOWN_LOG=${logging}} \
        timeout -k 30 $((left < most ? left : most)) \
        ./mach test-wpt --processes 4 --bin target/debug/servoshell --binary target/debug/servoshell \
        --binary-arg=--multiprocess --binary-arg=--sandbox --log-raw "${work}/${name}.raw" \
        "tests/wpt/tests/${directory}" > "${work}/${name}.out" 2>&1 || status=$?
    for pid in $(ours 'target/debug/servoshell'); do
        kill -KILL "${pid}" 2> /dev/null || true
    done
    touch "${work}/${name}.raw"
    grep -ahE 'preck-lockdown(-log)?: ' "${work}/${name}.raw" > "${work}/${name}.wpt-log" || true
    echo "- ${directory}: exit status ${status} after $(($(date +%s) - began)) s," \
        "$(grep -ac '"action": *"test_end"' "${work}/${name}.raw" || true) tests ended" > "${work}/line"
    crashed=
    if [[ ${enforced} ]]; then
        crashed=$(jq -Rr 'fromjson? | select(.action == "test_end" and .status == "CRASH") | .test' \
            "${work}/${name}.raw")
        echo "$(cat "${work}/line"), $(grep -c . <<< "${crashed}" || true) with CRASH," \
            "$(locked "${work}/${name}.wpt-log")" > "${work}/line"
        if grep -q 'NO content process' "${work}/line"; then
            echo "- ${directory}: no content process was locked down" >> "${work}/findings"
        fi
        if [[ ${crashed} ]]; then
            echo "- ${directory}: $(grep -c . <<< "${crashed}") tests ended with CRASH" >> "${work}/findings"
        fi
    fi
    cat "${work}/line" >> "${results}/summary.md"
    if [[ ${crashed} ]]; then
        sed 's/^/    CRASH /' <<< "${crashed}" >> "${results}/summary.md"
    fi
    tail -n 15 "${work}/${name}.out"
    rm -f "${work}/${name}.raw"
    # Kept as they come, for a run that is ended from outside.
    cat "${work}"/*.wpt-log > "${work}/wpt.all"
    calls "${work}/wpt.all" > "${results}/wpt-unlisted.tsv"
    peaks
done

kill "${sampler}" 2> /dev/null || true
peaks

# refused LOG...: for each kind of process and refusal, the number of processes. A refused call is
# named by its name alone; a file that was not let be read, which only the first process writes,
# by its path (in the raw log of the web platform tests with a `\` before each quotation mark),
# with the numbers of threads made the same.
refused() {
    {
        { grep -ahoE 'preck-lockdown: [a-z]+ process [0-9]+: [a-z0-9_]+[( ][^"\\]*' "$@" || true; } |
            { grep -vE 'open, socket and exec|: that is enough' || true; } |
            sed -E 's#^preck-lockdown: ([a-z]+) process ([0-9]+): ([a-z0-9_]+).*$#\1\t\3\t\2#'
        { grep -ahoE 'preck-lockdown-log: [a-z]+ process [0-9]+: opened a file that is not listed: (\\?"[^"\\]*|a path [a-z ]+)' "$@" || true; } |
            sed -E 's#^preck-lockdown-log: ([a-z]+) process ([0-9]+): opened a file that is not listed: (\\?")?(.*)$#\1\topen \4\t\2#' |
            sed -E 's#/task/[0-9]+/#/task/<id>/#'
    } | sort -u | cut -f1,2 | uniq -c | sed -E 's#^ *([0-9]+) (.*)$#\2\t\1#'
}

refused "${work}"/*.log "${work}"/*.wpt-log > "${results}/refused.tsv"

for file in peaks.txt smoke-unlisted.tsv refused.tsv wpt-unlisted.tsv; do
    [[ -e ${results}/${file} ]] || continue
    printf '\n## %s\n\n~~~\n' "${file}" >> "${results}/summary.md"
    head -n 200 "${results}/${file}" >> "${results}/summary.md" || true
    echo '~~~' >> "${results}/summary.md"
done
if [[ -s ${work}/findings ]]; then
    { printf '\n## Findings\n\n'; cat "${work}/findings"; } >> "${results}/summary.md"
    exit 1
fi
