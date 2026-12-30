# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0. If a copy of
# the MPL was not distributed with this file, You can obtain one at https://mozilla.org/MPL/2.0/.
set -e
./mach build --release
python3 etc/job/probe3.py target/release/servoshell "${JOB_RESULTS:-$OUT}"
