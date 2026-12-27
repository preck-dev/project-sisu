#!/usr/bin/env bash

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# shapes.sh PROGRAMS_DIR ROUNDS: shapes.js on every engine in turn; prints round, engine, loop, milliseconds, checksum.
# PROGRAMS_DIR holds the programs of README.md; V8 is the one in `node`.

set -o errexit
set -o nounset
set -o pipefail

programs="${1}"
rounds="${2}"
here="$(cd "$(dirname "${0}")" && pwd)"
page="$(mktemp --suffix=.html)"
printf '<script src="file://%s/shapes.js"></script>' "${here}" > "${page}"

# The lines `SHAPE loop ms checksum` among whatever else a program prints.
row() {
    grep -ao 'SHAPE [a-z0-9]* [0-9.]* [0-9-]*' | while read -r _ loop ms sum; do
        printf '%s\t%s\t%s\t%s\t%s\n' "${1}" "${2}" "${loop}" "${ms}" "${sum}"
    done
}

printf 'round\tengine\tloop\tms\tchecksum\n'
for round in $(seq "${rounds}"); do
    for engine in servoshell-all sm-nojit sm-blinterp sm-baseline sm-full; do
        timeout 120 "${programs}/${engine}" --headless --exit "file://${page}" 2>&1 | row "${round}" "${engine}"
    done
    node --jitless "${here}/shapes.js" 2>/dev/null | row "${round}" v8-jitless
    node --always-sparkplug --no-maglev --no-turbofan "${here}/shapes.js" | row "${round}" v8-sparkplug
    node "${here}/shapes.js" | row "${round}" v8-full
done
