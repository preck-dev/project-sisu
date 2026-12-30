#!/usr/bin/env bash

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
#
# A job for the `Job` workflow (docs/checks.md, "Jobs by hand"): builds the probe with and without the
# change of pull request 1412 and runs both. Run it from a checkout of a commit that has this folder.
set -o errexit
set -o nounset
set -o pipefail

export CARGO_PROFILE_RELEASE_LTO=off CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16
export OUT="${JOB_RESULTS:?}"
here=docs/measurements/frame-groups
# The commit before pull request 1412 was merged.
before=193855940f48687f7408930d0dfa3b8376ea3921

build() {
    cargo test --release --locked -p servo --test probe_frames --no-run --message-format=json \
        > "${OUT}/build.json"
    program=$(python3 -c 'import json, sys
for line in open(sys.argv[1]):
    message = json.loads(line)
    if message.get("executable") and message.get("target", {}).get("name") == "probe_frames":
        print(message["executable"])' "${OUT}/build.json")
    cp "${program}" "${OUT}/probe-$1"
    rm "${OUT}/build.json"
}

cp "${here}/probe.rs" components/servo/tests/probe_frames.rs
# The crate finds no test programs by itself (issue #2318): the probe needs a `[[test]]` to be one.
printf '\n[[test]]\nname = "probe_frames"\n' >> components/servo/Cargo.toml
# The build with the change also says which documents get a group that they did not get before.
git apply "${here}/count.diff"
build after
git checkout components/layout/display_list
git fetch --depth 1 origin "${before}"
git checkout "${before}" -- components/layout/display_list
touch components/layout/display_list/*.rs
# Stops here if the sources are not those from before the change.
git diff --exit-code "${before}" -- components/layout/display_list
build before

python3 "${here}/run.py" "${ROUNDS:-5}" "${here}/pages.txt" ${ONLY:+"${ONLY}"}
rm "${OUT}/probe-before" "${OUT}/probe-after"
rm -r "${OUT}/pages"
