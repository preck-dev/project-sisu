#!/usr/bin/env bash

# Copyright (c) Preck.Dev

# Issue #2942: the Windows release program of the window with the change, LTO off, to look at a
# dragged tab on a screen. A job by hand.
set -o errexit
set -o nounset
set -o pipefail

export CARGO_PROFILE_RELEASE_LTO=false
export CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16

# mach ends with "No Servo binary found" after a good build of preck-shell alone.
./mach build --release --media-stack dummy --locked -p preck-shell ||
    test -f target/release/preck-shell.exe
mkdir -p "$JOB_RESULTS/after"
cp target/release/preck-shell.exe "$JOB_RESULTS/after/"
for dll in libEGL.dll libGLESv2.dll; do
    find target/release -name "$dll" -print -quit | xargs -I{} cp {} "$JOB_RESULTS/after/"
done
