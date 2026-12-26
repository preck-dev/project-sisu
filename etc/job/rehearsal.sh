#!/usr/bin/env bash
# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# The second rehearsal of a release on Windows (issue #1751). Nothing is published, and nothing here is for merging.
# The zip as release-build.yml makes it, with the recorded profile; a profile between the last release and this
# one, both ways; then the program from the zip: the window's own checks, the private window three times, UI
# Automation, start and memory against the last release.
set -uo pipefail
export PYTHONUTF8=1
VERSION=0.6.0
LAST=0.5.1

RESULTS="$(cygpath -m "$JOB_RESULTS")"
TEMP_DIR="$(cygpath -m "$RUNNER_TEMP")"
failed=0
said() {
    echo "RESULT $1: exit code $2, $((SECONDS / 60)) minutes since the start" | tee -a "$RESULTS/summary.md"
    [[ "$2" == 0 ]] || failed=1
}

mkdir -p "$TEMP_DIR/last"
curl -sSfL --retry 4 -o "$TEMP_DIR/last.zip" \
    "https://github.com/preck-dev/project-sisu/releases/download/v$LAST/shell-$LAST-windows-x64.zip" || exit 1
echo "a9e1901a632116c57559cc305e25fdeb6f41cf38716705f9ca95e4b50409944a  $TEMP_DIR/last.zip" | sha256sum -c - || exit 1
python -m zipfile -e "$TEMP_DIR/last.zip" "$TEMP_DIR/last" || exit 1
OLD="$TEMP_DIR/last/preck-shell.exe"
python etc/job/uia_from_zip.py "$OLD" --only-write || exit 1

python etc/job/release_steps.py "$VERSION" "$RESULTS"
code=$?
said "the zip with a recorded profile" "$code"
if [[ "$code" == 1 ]]; then
    python etc/job/release_steps.py "$VERSION" "$RESULTS" --plain
    said "the zip without a recorded profile" "$?"
fi
NEW="$TEMP_DIR/unzipped/preck-shell.exe"
[[ -f "$NEW" ]] || { echo "there is no program to try"; exit 1; }

python etc/job/profile_between_versions.py "$OLD" "$NEW" "$RESULTS/between" 2>&1 | tee "$RESULTS/between.txt"
said "a profile between the versions" "${PIPESTATUS[0]}"

for option in --check-windows --check-private-look --check-start-pages --check-stop; do
    picture=()
    [[ "$option" == --check-stop ]] || picture=(--screenshot "$RESULTS/picture$option.png")
    timeout 300 "$NEW" "$option" "${picture[@]}" > "$RESULTS/run$option.txt" 2>&1
    said "$option" "$?"
done
timeout 300 "$NEW" --check-downloads --profile "$TEMP_DIR/dl-profile" --downloads-folder "$TEMP_DIR/dl-files" \
    > "$RESULTS/run--check-downloads.txt" 2>&1
said "--check-downloads" "$?"
for turn in first second third; do
    timeout 600 python etc/ci/check_private_session.py "$NEW" > "$RESULTS/private-$turn.txt" 2>&1
    said "check_private_session.py, $turn run" "$?"
done
timeout 1800 python etc/job/uia_from_zip.py "$NEW" > "$RESULTS/uia.txt" 2>&1
said "UI Automation" "$?"
timeout 2700 python etc/job/start_and_memory.py "$OLD" "$NEW" "$RESULTS" > "$RESULTS/start-and-memory.txt" 2>&1
said "start and memory" "$?"
exit "$failed"
