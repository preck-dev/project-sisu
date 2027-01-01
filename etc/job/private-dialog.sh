#!/usr/bin/env bash

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# The test of the options of the file dialog of a private window (issue #2492,
# preck/shell/src/private_dialog.rs): the real dialog of Windows is opened with an owner window
# and driven. It is to open in the start folder, give the one file that is chosen, and leave
# nothing in the recent items and no folder in the dialogs' lists. The dialog of an ordinary
# window is the control. Run on Windows, by hand: `gh workflow run job.yml ... -f
# script=etc/job/private-dialog.sh -f system=windows` (docs/checks.md, "Jobs by hand").

set -o errexit
set -o nounset
set -o pipefail

out="${JOB_RESULTS}"
cargo build --manifest-path etc/job/private-dialog/Cargo.toml
probe="$(find "${CARGO_TARGET_DIR:-etc/job/private-dialog/target}" -name private-dialog-probe.exe -print -quit)"

work="$(mktemp -d)"
mkdir -p "${work}/a" "${work}/start" "${work}/b"
echo 1 > "${work}/a/private-one.txt"
echo 2 > "${work}/start/in-start.txt"
echo 3 > "${work}/b/ordinary-two.txt"
failed=0

# What Windows keeps of a chosen file and its folder. Not `CIDSizeMRU`: the size of the dialog
# is kept under its identity. Nor a list with no entry (`FFFFFFFF`), which Windows makes the
# first time a dialog is opened.
snap() {
    local key
    for key in 'ComDlg32\OpenSavePidlMRU' 'ComDlg32\LastVisitedPidlMRU' 'RecentDocs'; do
        # A list that is not there yet has no lines.
        MSYS_NO_PATHCONV=1 reg query "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\${key}" /s 2>/dev/null |
            grep REG_ | grep -v 'MRUListEx *REG_BINARY *FFFFFFFF' || true
    done
    ls -1 "${APPDATA}/Microsoft/Windows/Recent"
}

run() { # name mode start choice kept(nothing|something)
    local status=0 kept=nothing
    sleep 3
    snap > "${out}/${1}.before"
    timeout 90 "${probe}" "${2}" "$(cygpath -w "${3}")" "${4}" || status=$?
    sleep 5
    snap > "${out}/${1}.after"
    diff "${out}/${1}.before" "${out}/${1}.after" > "${out}/${1}.diff" || kept=something
    echo "RUN ${1}: exit ${status}, kept ${kept} (expected ${5})"
    cat "${out}/${1}.diff"
    if [[ "${status}" != 0 || "${kept}" != "${5}" ]]; then
        echo "FAILED: ${1}"
        failed=1
    fi
}

# A path in full, then a bare name, which is found only if the dialog opened in the start
# folder, then a name that is not valid UTF-16.
run private-path private "${work}/start" "$(cygpath -w "${work}/a/private-one.txt")" nothing
run private-start private "${work}/start" in-start.txt nothing
run private-odd private "${work}/start" odd nothing
run ordinary ordinary "${work}/start" "$(cygpath -w "${work}/b/ordinary-two.txt")" something
exit "${failed}"
