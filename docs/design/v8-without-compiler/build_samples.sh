#!/usr/bin/env bash

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# The build for Boa's samples: a recorded profile as in a release, with frame pointers, line tables and full names.
# All of it goes through RUSTFLAGS, for the recording and for the build. Cargo's own settings (debug, strip) and another
# name mangling change the names of the functions: the profile then fits none of them, and rustc does not say so.
set -o errexit
set -o nounset
set -o pipefail
export CARGO_TARGET_DIR="${OUT}/target-named"
program="${CARGO_TARGET_DIR}/release/preck-js-measure"
export RUSTFLAGS="-Csymbol-mangling-version=v0 -Cforce-frame-pointers=yes -Cdebuginfo=1 -Cstrip=none"
python3 etc/pgo/build.py --work "${OUT}/pgo-named" --program "${program}" --as preck-js-measure -- \
  cargo build --release --locked -p preck-js-measure --no-default-features --features boa 2>&1 | grep -v Compiling
cp "${program}" "${OUT}/lab/bin/pjm-samples"
size "${OUT}"/lab/bin/pjm-{pgo,plain,samples}
