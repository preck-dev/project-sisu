#!/usr/bin/env bash

# Copyright (c) Preck.Dev

# Issue #2941: a Windows release program with timing lines, as on dev ("after") and with the
# cursor requests answered as they come, as before pull request 2922 ("before"), LTO off, to
# compare in turns. A job by hand.
set -o errexit
set -o nounset
set -o pipefail

export CARGO_PROFILE_RELEASE_LTO=false
export CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16

build() {
    python3 etc/job/trace.py
    rm -f target/release/preck-shell.exe
    # mach ends with "No Servo binary found" after a good build of preck-shell alone.
    ./mach build --release --media-stack dummy --locked -p preck-shell --no-default-features --features window,spidermonkey || test -f target/release/preck-shell.exe
    mkdir -p "$JOB_RESULTS/$1"
    cp target/release/preck-shell.exe "$JOB_RESULTS/$1/"
    git checkout -- components preck
}

git log -1 --format=%H > "$JOB_RESULTS/commit.txt"
build after
git apply -R etc/job/mend.patch
build before
ls -lR "$JOB_RESULTS"
