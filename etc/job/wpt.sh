#!/usr/bin/env bash

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
#
# The web platform tests of #2687, the engine of after (one part).
set -euo pipefail
./mach build --release
./mach test-wpt --release --always-succeed --log-raw "$JOB_RESULTS/raw-$JOB_PART.log" \
  css/cssom-view uievents pointerevents pointerlock
