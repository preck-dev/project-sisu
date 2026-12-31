#!/usr/bin/env bash

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# A job by hand for issue #2498: the Linux archive from the tag v0.8.3, which is not changed.

set -o errexit
set -o nounset
set -o pipefail

# The link with fat LTO needs more than the runner's 16 GB (run 52978867037: rustc was killed).
free -h
sudo fallocate -l 16G /swap-link
sudo chmod 600 /swap-link
sudo mkswap /swap-link
sudo swapon /swap-link
free -h
df -h /

tools="${PWD}/etc/ci/linux-release/run.sh"
git clone --quiet --depth 1 --branch v0.8.3 "${GITHUB_SERVER_URL}/${GITHUB_REPOSITORY}" "${RUNNER_TEMP}/tag"
git -C "${RUNNER_TEMP}/tag" log -1 --format='Building %H (%s)'
python3 etc/ci/check_release_version.py v0.8.3 "${RUNNER_TEMP}/tag/preck/shell/Cargo.toml"
python3 etc/ci/check_legal_texts.py "${RUNNER_TEMP}/tag"

REPOSITORY="${GITHUB_SERVER_URL}/${GITHUB_REPOSITORY}" \
    ORIGIN="run ${GITHUB_RUN_ID} of a job by hand" \
    bash "${tools}" "${RUNNER_TEMP}/tag" "${JOB_RESULTS}" v0.8.3 v0.8.3 shell-0.8.3-linux-x86_64
