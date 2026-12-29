#!/usr/bin/env bash

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# The browser window on SpiderMonkey and on Boa: loading, work after the load, the collector's pauses and
# memory, on Linux and on Windows (issue #1871). From the root of the checkout, on a desktop (on Linux
# `xvfb-run` is used where there is none):
#
#     bash docs/measurements/boa-window/run.sh OUT_DIR
#
# builds both as released (etc/pgo/build.py: each records its own profile) and measures. The two halves can
# run on their own, as the jobs on GitHub do:
#
#     run.sh OUT_DIR build sm|boa     -> OUT_DIR/bin/
#     run.sh OUT_DIR measure          -> OUT_DIR/results.jsonl, OUT_DIR/summary.md
#
# OUT_DIR/logs holds what pages of other people printed: keep it out of the repository and public logs.

set -o errexit
set -o nounset
set -o pipefail

mkdir -p "${1:?usage: run.sh OUT_DIR [build sm|boa | measure]}"
out=$(cd "$1" && pwd)
step=${2:-all}
here=$(dirname "$0")
exe=""
media=()
if [[ "${OS:-}" == "Windows_NT" ]]; then
    exe=".exe"
    media=(--media-stack dummy)
    # A path that Windows' own programs read, with no space in it.
    out=$(cygpath -m "${out}")
fi
python=(uv run --frozen python)

build() {
    local engine=$1
    local features=(--no-default-features --features "window,spidermonkey")
    mkdir -p "${out}/bin" target/release
    # "mach build" ends with an error while there is no servoshell to be found.
    [[ -e "target/release/servoshell${exe}" ]] || : >"target/release/servoshell${exe}"
    if [[ ${engine} == boa ]]; then
        features=(--no-default-features --features window,boa)
        cargo fetch --locked
    fi
    # The collectors' variables reach content processes, and Boa prints its pauses: for this build only.
    "${python[@]}" "${here}/gc_log.py" on "${engine}"
    trap "uv run --frozen python '${here}/gc_log.py' off ${engine}" EXIT
    rm -rf "${out}/pgo-${engine}"
    local display=()
    if [[ -z "${exe}" && -z "${DISPLAY:-}" ]]; then
        display=(xvfb-run -a -s "-screen 0 1280x1024x24")
    fi
    ${display[@]+"${display[@]}"} "${python[@]}" etc/pgo/build.py --work "${out}/pgo-${engine}" \
        --program "target/release/preck-shell${exe}" --as preck-shell -- \
        ./mach build --release --locked -p preck-shell ${media[@]+"${media[@]}"} ${features[@]+"${features[@]}"}
    cp "target/release/preck-shell${exe}" "${out}/bin/preck-shell-${engine}${exe}"
    if [[ -n "${exe}" ]]; then
        cp target/release/*.dll "${out}/bin/"
    fi
    "${python[@]}" "${here}/gc_log.py" off "${engine}"
    trap - EXIT
}

measure() {
    local display=()
    if [[ -z "${exe}" && -z "${DISPLAY:-}" ]]; then
        display=(xvfb-run -a -s "-screen 0 1280x1024x24")
    fi
    ${display[@]+"${display[@]}"} "${python[@]}" "${here}/measure.py" "${out}"
}

case ${step} in
    build) build "${3:?sm or boa}" ;;
    measure) measure ;;
    all)
        build sm
        build boa
        measure
        ;;
    *) echo "unknown step: ${step}" >&2 && exit 2 ;;
esac
