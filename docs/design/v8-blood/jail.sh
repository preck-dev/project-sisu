#!/usr/bin/env bash

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# jail.sh [--net] COMMAND...: runs a command that sees this folder at /mnt, the system read-only, and nothing else of the
# machine: no other folder of the build user, no process of others, and no network unless --net is given.
set -o errexit
set -o nounset
set -o pipefail

LAB=$(cd "$(dirname "$0")" && pwd)
net=(-n); [[ "${1:-}" == --net ]] && { net=(); shift; }
exec env -i LAB="${LAB}" CONFIGS="${CONFIGS:-}" unshare -Urm --pid --fork --mount-proc "${net[@]}" bash -c '
set -e
mount --bind "${LAB}" /mnt
for d in /home /build /root /srv /opt /var/tmp /run/user /tmp; do [[ -d "${d}" ]] && mount -t tmpfs none "${d}"; done
cd /mnt; unset LAB OLDPWD
ulimit -s 65536 || true
export HOME=/mnt/home PATH=/mnt/llvm/bin:/mnt/blood:/mnt/node/bin:/usr/bin:/bin LANG=C.UTF-8 LD_LIBRARY_PATH=/mnt/llvm/lib/x86_64-unknown-linux-gnu:/mnt/llvm/lib
mkdir -p "${HOME}"
exec "$@"' jail "$@"
