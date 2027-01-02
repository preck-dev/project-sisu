#!/usr/bin/env bash

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# The Linux archive of the browser window (issue #2498, docs/checks.md, "Releases"): builds it in a
# container of Ubuntu 22.04, the oldest system it is meant for, and tries it in containers of each
# system that docs/shell.md names. It needs docker, and publishes nothing.
#
#   archive.sh SOURCE OUT TAG SOURCE_REF ASSET
#
# SOURCE is a checkout of what is built, OUT gets the archive, its SHA-256 file and the recorded
# profile, and OUT/tests what the trials printed. TAG is what the program calls itself after,
# SOURCE_REF what the licence pages name as the place of the source.

set -o errexit
set -o nounset
set -o pipefail

source_dir="$(realpath "${1}")"
mkdir -p "${2}"
out_dir="$(realpath "${2}")"
tools_dir="$(dirname "$(realpath "${0}")")"
tag="${3}"
source_ref="${4}"
asset="${5}"
engine="${RELEASE_ENGINE:-spidermonkey}"
features="$(python3 "${tools_dir}/../release_engine.py" features "${engine}" "${source_dir}/preck/shell/Cargo.toml")"

docker run --rm \
    --volume "${source_dir}:/source" \
    --volume "${tools_dir}:/tools:ro" \
    --volume "${out_dir}:/out" \
    --env TAG="${tag}" \
    --env SOURCE_REF="${source_ref}" \
    --env ASSET="${asset}" \
    --env PLAIN="${PLAIN:-false}" \
    --env WINDOW_FEATURES="${features}" \
    --env ORIGIN="${ORIGIN:-a build by hand}" \
    --env REPOSITORY="${REPOSITORY}" \
    --env OWNER="$(id -u):$(id -g)" \
    ubuntu:22.04 bash /tools/build.sh

# The program holds the engine that was asked for and not the other (issue #2209).
unpacked="$(mktemp -d)"
tar -xzf "${out_dir}/${asset}.tar.gz" -C "${unpacked}"
python3 "${tools_dir}/../release_engine.py" holds "${engine}" "${unpacked}/${asset}/preck-shell.bin"
# The window reads no file of the repository's `resources` (Servo's logos, files for tests): what
# the engine needs is compiled into it, and the archive holds no such folder (issue #2736).
if [[ -e "${unpacked}/${asset}/resources" ]]; then
    echo "The archive holds the folder resources"
    exit 1
fi
# The notices of the Wayland protocol files and the text of their licence (issue #2734).
for file in licences/wayland/blur.xml licences/LGPL-2.1.txt; do
    if [[ ! -s "${unpacked}/${asset}/${file}" ]]; then
        echo "The archive does not hold ${file}"
        exit 1
    fi
done
rm -rf "${unpacked}"

bash "${tools_dir}/test.sh" "${out_dir}" "${asset}" "${tag#v}"
