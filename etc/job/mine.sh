# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0. If a copy of
# the MPL was not distributed with this file, You can obtain one at https://mozilla.org/MPL/2.0/.
set -e
if [ "$JOB_PART" = 1 ]; then
  ./mach build --release
else
  ./mach build --release --features spidermonkey
fi
python3 etc/job/probe.py target/release/servoshell "$JOB_RESULTS"
