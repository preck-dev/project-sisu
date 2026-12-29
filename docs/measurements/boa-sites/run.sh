#!/usr/bin/env bash

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Builds servoshell of this checkout with SpiderMonkey and with Boa, both as released, and visits the
# target sites with both (issue #1830). From the root of the checkout:
#
#     bash docs/measurements/boa-sites/run.sh OUT_DIR [options of visit.py]
#
# OUT_DIR holds pages and names of other people's sites: keep it out of the repository and of public logs.

set -o errexit
set -o nounset
set -o pipefail

out=$(realpath -m "${1:?usage: run.sh OUT_DIR [options of visit.py]}")
shift
mkdir -p "${out}/bin"

./mach build --release --locked --features spidermonkey
cp target/release/servoshell "${out}/bin/servoshell-sm"
# After servoshell: `mach build` ends with an error while there is no servoshell to be found.
./mach build --release --locked -p preck-headless
cp target/release/preck-headless "${out}/bin/preck-headless"
./mach build --release --locked --features boa
cp target/release/servoshell "${out}/bin/servoshell-boa"
# Boa's build compiles WebAssembly in a program of its own, which it looks for beside itself.
cp target/release/preck-wasm-compiler "${out}/bin/preck-wasm-compiler"

export PRECK_HEADLESS="${out}/bin/preck-headless"
export SERVOSHELL_SM="${out}/bin/servoshell-sm"
export SERVOSHELL_BOA="${out}/bin/servoshell-boa"
here=$(dirname "$0")
python3 "${here}/visit.py" "${out}/sites" "$@"
python3 "${here}/visit.py" "${out}/sites" --report > "${out}/report.tsv"
