#!/usr/bin/env bash

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# A page with pictures in AVIF, in the engine with the whole feature (issue #2829).

set -o errexit
set -o nounset
set -o pipefail

# The code of the pull request; this branch holds only the script.
git fetch --depth 1 origin refs/pull/2987/head
git checkout --force FETCH_HEAD

sudo apt-get update
sudo apt-get install -y --no-install-recommends nasm libasound2-dev
cargo test --locked -p servo --features media-video-in-page-process --test engine -- \
    avif_is_shown image_codec 2>&1 | tee "${JOB_RESULTS}/engine.log" | grep -E '^test |^error|panicked'
