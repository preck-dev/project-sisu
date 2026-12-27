#!/usr/bin/env bash

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Issue 15 of milestone 4 of the Boa plan (docs/design/boa-swap/milestone-4.md, sections 3 (item 6) and 7), and
# issue #614. Renders a page of this folder with a servoshell, and says whether the run is what it should be.
# PAGE is the name of the file; without one it is build-check.html, the build-check page of docs/building.md.
#
#   check-page.sh plain SERVOSHELL OUT.png [PAGE]   one process: servoshell --temporary-storage --headless --exit --output OUT.png PAGE
#   check-page.sh ban   SERVOSHELL OUT.png [PAGE]   content process under the test lockdown:
#                  servoshell --multiprocess --sandbox --temporary-storage --headless --exit --output OUT.png PAGE
#   check-page.sh processes SERVOSHELL OUT.png [PAGE]   the command of `ban`, with nothing required of the log:
#                                   for Windows, where the lockdown writes no line (issue #633)
#   check-page.sh same  A.png B.png                 the two files are the same bytes
#
# When both files are there and differ, `same` prints the log of servoshell of each (A.png.log, B.png.log), and, if
# CHECK_PAGE_KEEP names a folder, copies the pictures and their logs into it (issue #1169).
#
# PAGE can be `http:` and the name of the file: python3 then serves this folder on a free port of 127.0.0.1 for the
# run, for a page that needs an origin (build-check-stubs.html, issue 631). Arguments after PAGE are servoshell's.
#
# Since issue 540 the folder also has build-check-slots.html, which has a <details> with content and a shadow tree
# with a slotted node: the nodes that layout reads through a slot (a Boa build once read them through a cast that is
# undefined behaviour).
#
# `plain` and `ban` fail when servoshell does not end with status 0 in 120 seconds, when it logs a panic (a stub of
# the Boa build that was reached panics: D3 of the milestone), when it writes no PNG, and `ban` also when no content
# process said that it was locked down with new machine code banned, on a line that the first process marked as that
# process's (issue #936). On Linux that line is the lockdown's own; on Windows the process writes it when Windows
# has refused it new machine code (issue #1870). servoshell's log goes to OUT.png.log and is
# printed when the check fails. The program is the SpiderMonkey build's or the Boa build's; the command is the same.
# On Windows the script runs in Git's bash (issue #633), which has `cygpath`.
set -o errexit
set -o nounset
set -o pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

fail() {
    echo "check-page.sh: ${*}" >&2
    exit 1
}

# A PNG file starts with these eight bytes.
is_png() {
    [[ "$(head -c 8 "${1}" | od -An -tx1 | tr -d ' \n')" == "89504e470d0a1a0a" ]]
}

# Serves this folder until the script ends, and sets `served` to its address.
serve() {
    local log="${1}" port=""
    : >"${log}"
    python3 -u -m http.server --bind 127.0.0.1 --directory "${here}" 0 >"${log}" 2>&1 &
    # shellcheck disable=SC2064 # The process of now.
    trap "kill ${!}" EXIT
    for _ in $(seq 300); do
        port="$(sed -n 's/^Serving HTTP on .* port \([0-9]*\) .*/\1/p' "${log}")"
        [[ -z "${port}" ]] || break
        sleep 0.1
    done
    [[ -n "${port}" ]] || fail "python3 did not serve ${here}: $(cat "${log}")"
    served="http://127.0.0.1:${port}"
    python3 "${here}/../../../../etc/ci/wait_for_server.py" "${served}/${2}" ||
        fail "python3 did not serve ${here}: $(cat "${log}")"
}

render() {
    local mode="${1}" program="${2}" output="${3}" page="${4:-build-check.html}"
    # A storage of its own for each run (issue #1288). The port of an http: page can come again, and the origin with
    # it, so a run would find what an earlier one stored. build-check-stubs.html waits for upgradeneeded, which a
    # database that is already there does not send, so that run never ends.
    local options=(--temporary-storage --headless --exit --output "${output}" "${@:5}")
    if [[ "${mode}" != plain ]]; then
        options=(--multiprocess --sandbox "${options[@]}")
    fi
    local log="${output}.log" url="file://${here}/${page}"
    if [[ "${page}" == http:* ]]; then
        serve "${output}.server.log" "${page#http:}"
        url="${served}/${page#http:}"
    # Git's bash on Windows names a folder /d/a/..., which the program does not know.
    elif command -v cygpath >/dev/null; then
        url="file:///$(cygpath -m "${here}/${page}")"
    fi
    rm -f "${output}"
    local status=0
    RUST_BACKTRACE=1 timeout 120 "${program}" "${options[@]}" "${url}" >"${log}" 2>&1 || status=${?}
    local problem=""
    if [[ "${status}" -ne 0 ]]; then
        problem="servoshell ended with status ${status} (124 is the 120 second limit)"
    elif grep -qE "panicked|panic_hook|The page could not be shown" "${log}"; then
        problem="servoshell logged a panic or a page that could not be shown"
    elif [[ ! -s "${output}" ]] || ! is_png "${output}"; then
        problem="servoshell wrote no PNG file"
    elif [[ "${mode}" == ban ]] && ! grep -qE \
        "^\[content ([0-9]+)\] preck-lockdown: content process \1: (open, socket and exec are refused .*)?new machine code is banned" \
        "${log}"; then
        problem="no content process said that it was locked down with new machine code banned (it did not start, or the ban was not on)"
    fi
    if [[ -n "${problem}" ]]; then
        echo "--- log of servoshell (${log})" >&2
        cat "${log}" >&2
        fail "${mode}: ${problem}"
    fi
    echo "check-page.sh: ${mode}: ok, $(wc -c <"${output}") bytes, sha256 $(sha256sum "${output}" | cut -d' ' -f1)"
}

# Prints the logs of servoshell of two pictures that differ, and keeps the pictures and the logs.
differing() {
    local picture file
    for picture in "${@}"; do
        if [[ -f "${picture}.log" ]]; then
            echo "--- log of servoshell (${picture}.log)" >&2
            cat "${picture}.log" >&2
        fi
        [[ -n "${CHECK_PAGE_KEEP:-}" ]] || continue
        mkdir -p "${CHECK_PAGE_KEEP}"
        for file in "${picture}" "${picture}.log" "${picture}.server.log"; do
            [[ ! -f "${file}" ]] || cp "${file}" "${CHECK_PAGE_KEEP}/"
        done
    done
}

case "${1:-}" in
plain | ban | processes)
    [[ "${#}" -ge 3 ]] || fail "usage: check-page.sh ${1} SERVOSHELL OUT.png [PAGE [OPTION...]]"
    [[ -z "${4:-}" || -f "${here}/${4#http:}" ]] || fail "no page ${4} in ${here}"
    render "${@}"
    ;;
same)
    [[ "${#}" -eq 3 ]] || fail "usage: check-page.sh same A.png B.png"
    if ! cmp "${2}" "${3}"; then
        # A picture that is not there is a run that failed, and that run has printed its log.
        [[ ! -f "${2}" || ! -f "${3}" ]] || differing "${2}" "${3}"
        fail "${2} and ${3} are not the same bytes"
    fi
    echo "check-page.sh: same: ${2} and ${3} are the same $(wc -c <"${2}") bytes, sha256 $(sha256sum "${2}" | cut -d' ' -f1)"
    ;;
*)
    fail "usage: check-page.sh plain|ban|processes SERVOSHELL OUT.png [PAGE [OPTION...]], or check-page.sh same A.png B.png"
    ;;
esac
