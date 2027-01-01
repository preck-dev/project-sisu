#!/usr/bin/env bash

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# The build-check pictures of the SpiderMonkey and the Boa build, in one folder, are the same bytes (issue #2428,
# docs/checks.md, "The required checks"). build-linux.yml runs it from the root of a checkout.
set -o errexit
set -o nounset
set -o pipefail

pictures="$1"
check=docs/design/boa-swap/pictures/check-page.sh
bash "${check}" same "${pictures}/spidermonkey.png" "${pictures}/boa.png"
bash "${check}" same "${pictures}/spidermonkey.png" "${pictures}/boa-banned.png"
bash "${check}" same "${pictures}/spidermonkey-slots.png" "${pictures}/boa-slots.png"
bash "${check}" same "${pictures}/spidermonkey-slots.png" "${pictures}/boa-slots-banned.png"
