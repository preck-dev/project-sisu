#!/bin/bash
# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
#
# Writes the licence pages again (#1932 adds iana-time-zone) and checks them.
set -euo pipefail
v=0.9.3
tmp="$(mktemp -d)"
name="cargo-about-$v-x86_64-unknown-linux-musl"
curl --proto '=https' --tlsv1.2 -fsSL -o "$tmp/a.tar.gz" \
  "https://github.com/EmbarkStudios/cargo-about/releases/download/$v/$name.tar.gz"
echo "3ad1e94ea1e63d69d1961f4fb15ccbbe9575d906111f96d2cb4dce6df48f71b4  $tmp/a.tar.gz" | sha256sum -c -
tar -xzf "$tmp/a.tar.gz" -C "$tmp" --strip-components=1 "$name/cargo-about"
export PATH="$tmp:$PATH"
python3 etc/ci/cargo_fetch.py
python3 etc/ci/licence_pages.py write
git status --porcelain --untracked-files=no | tee "$JOB_RESULTS/status.txt"
git diff > "$JOB_RESULTS/pages.patch"
python3 etc/ci/licence_pages.py check
