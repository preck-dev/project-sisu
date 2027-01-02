#!/usr/bin/env bash

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Runs inside the Ubuntu 22.04 container that archive.sh starts: the release build of the browser window
# from /source, and the archive with its licence texts in /out.

set -o errexit
set -o nounset
set -o pipefail

export DEBIAN_FRONTEND=noninteractive
export CARGO_INCREMENTAL=0
export CARGO_TERM_COLOR=never
export CARGO_NET_RETRY=10
export PATH="${HOME}/.cargo/bin:${HOME}/.local/bin:${PATH}"

# What was built as root belongs to the runner again afterwards.
trap 'chown -R "${OWNER}" /out /source' EXIT

apt-get update
apt-get install -y --no-install-recommends ca-certificates curl git python3 sudo xz-utils file binutils
# What the program opens when it runs: the training of the recorded profile draws the window.
apt-get install -y xvfb xauth libegl1 libgl1 libgl1-mesa-dri libegl-mesa0 mesa-vulkan-drivers \
    libvulkan1 libx11-6 libx11-xcb1 libxcursor1 libxrandr2 libxi6 libxkbcommon0 libxkbcommon-x11-0 \
    libwayland-client0 libwayland-cursor0 libwayland-egl1 libfontconfig1 libdbus-1-3 fonts-dejavu-core

# The same version and sum as in build-linux.yml.
uv_version=0.11.16
uv_sha256=74947fe2c03315cf07e82ab3acc703eddef01aba4d5232a98e4c6825ec116131
mkdir -p "${HOME}/.local/bin"
curl --proto '=https' --tlsv1.2 -fsSL -o /tmp/uv.tar.gz \
    "https://github.com/astral-sh/uv/releases/download/${uv_version}/uv-x86_64-unknown-linux-gnu.tar.gz"
echo "${uv_sha256}  /tmp/uv.tar.gz" | sha256sum -c -
tar -xzf /tmp/uv.tar.gz -C "${HOME}/.local/bin" --strip-components=1 uv-x86_64-unknown-linux-gnu/uv
curl --proto '=https' --tlsv1.2 -fsSL https://sh.rustup.rs | sh -s -- -y --default-toolchain none --profile minimal

git config --global --add safe.directory '*'
cd /source
./mach bootstrap --yes --skip-lints --skip-nextest
rustc --version
python3 etc/ci/cargo_fetch.py --target x86_64-unknown-linux-gnu

commit="$(git rev-parse HEAD)"
version="$(sed -n 's/^version = "\([^"]*\)"/\1/p' preck/shell/Cargo.toml | head -n 1)"

# The licence page is compiled into the program, so the tag goes into it before the build.
python3 etc/ci/licence_pages.py fill "${SOURCE_REF}"
grep -qF "at the tag or commit ${SOURCE_REF}." preck/shell/LICENCES.html

engine=()
if [[ -n "${WINDOW_FEATURES}" ]]; then
    engine=(--no-default-features --features "${WINDOW_FEATURES}")
fi

# Every package of the Linux build has to be on the page. `cargo tree` and not `cargo metadata`,
# which puts the features of all programs of the workspace together (as check_native_code.py).
cargo tree --locked -p preck-shell "${engine[@]}" --target x86_64-unknown-linux-gnu \
    --edges normal,build --prefix none --format '{p}' > /tmp/packages.txt
python3 - << 'END'
import sys
from pathlib import Path

page = Path("preck/shell/LICENCES.html").read_text(encoding="utf-8")
packages = set()
for line in Path("/tmp/packages.txt").read_text(encoding="utf-8").splitlines():
    # A package with a path in brackets is ours.
    if line.strip() and "(/" not in line:
        name, version = line.split()[:2]
        packages.add(f"{name} {version.removeprefix('v')}")
missing = sorted(p for p in packages if f">{p}<" not in page)
print(f"licence page: {len(packages)} packages in the Linux build, {len(missing)} not on the page: {missing}")
sys.exit(1 if missing or not packages else 0)
END

# `mach` looks for the engine's own shell after any build; it is not built and not taken.
mkdir -p target/release
touch target/release/servoshell
build=(./mach build --release --media-stack dummy --locked -p preck-shell "${engine[@]}")
export PRECK_RELEASE_TAG="${TAG}"
rm -f target/release/preck-shell
if [[ "${PLAIN}" == "true" || ! -f etc/pgo/build.py ]]; then
    echo "One build, without a recorded profile"
    "${build[@]}" || [[ -x target/release/preck-shell ]]
    # The loop in WebAssembly that build.py runs after a build with a profile (issue #2677).
    if [[ -f etc/pgo/pages/wasm.html ]]; then
        xvfb-run -a -s "-screen 0 1920x1080x24" python3 etc/pgo/build.py --check-only \
            --program target/release/preck-shell --as preck-shell
    fi
else
    xvfb-run -a -s "-screen 0 1920x1080x24" python3 etc/pgo/build.py --work /tmp/profile-build \
        --program target/release/preck-shell --as preck-shell -- "${build[@]}"
    cp /tmp/profile-build/merged.profdata "/out/${ASSET}.profdata"
fi

program=target/release/preck-shell
if grep -aqE 'inflate 1\.[0-9.]+ Copyright' "${program}"; then
    echo "preck-shell holds the C zlib, not zlib-rs (issue #1251)"
    exit 1
fi

stage="/tmp/stage/${ASSET}"
rm -rf /tmp/stage
mkdir -p "${stage}/licences/system"
cp "${program}" "${stage}/preck-shell.bin"
strip "${stage}/preck-shell.bin"
cp /tools/launcher "${stage}/preck-shell"
chmod 755 "${stage}/preck-shell" "${stage}/preck-shell.bin"
cp preck/shell/LICENCES.html LICENSE "${stage}/"

# The notices of Rust's standard library, which is compiled into the program: it fails without the
# file of the version in rust-toolchain.toml.
python3 etc/ci/rust_notices.py "${stage}/licences"
# Every font inside the program is named on its page.
python3 etc/ci/check_fonts.py "${stage}/LICENCES.html" "${stage}/preck-shell.bin"

# blur.xml and the text of the LGPL 2.1 travel with the program (issue #2734); it fails without them, and
# when the program holds code of a protocol file that has no notice on the page.
python3 etc/ci/licence_sources.py "${stage}"

# The libraries that the program names must be the ones that the list says: a new one stops here.
needed="$(readelf -d "${stage}/preck-shell.bin" | sed -n 's/.*(NEEDED).*\[\(.*\)\]/\1/p' | sort)"
echo "Libraries that the program names:"
echo "${needed}"
for library in ${needed}; do
    case "${library}" in
        libfontconfig.so.1 | libstdc++.so.6 | libgcc_s.so.1 | libc.so.6 | libm.so.6 | libdl.so.2 | \
            libpthread.so.0 | librt.so.1 | ld-linux-x86-64.so.2) ;;
        *)
            echo "A library that no list names: ${library}"
            exit 1
            ;;
    esac
done
echo "The newest glibc that the program asks for:"
objdump -T "${stage}/preck-shell.bin" | grep -o 'GLIBC_[0-9.]*' | sort -uV | tail -n 1

# The libraries of the system, with the licence file of the package that each is from. None of them
# is in the archive.
opened=(libX11.so.6 libX11-xcb.so.1 libXcursor.so.1 libXrandr.so.2 libXi.so.6 libxkbcommon.so.0
    libxkbcommon-x11.so.0 libwayland-client.so.0 libwayland-cursor.so.0 libwayland-egl.so.1
    libEGL.so.1 libGL.so.1 libvulkan.so.1)
# Opened too, but the browser starts without it: the file window of the desktop.
optional=(libdbus-1.so.3)
list="${stage}/licences/SYSTEM-LIBRARIES.txt"
{
    echo "Libraries that this download brings: none."
    echo
    echo "Libraries that it expects from the system. They are not in this archive; the licence file"
    echo "of each, as Ubuntu 22.04 ships it, is in the folder system beside this file."
    echo
    printf '%-28s %-10s %s\n' "library" "how" "licence file"
} > "${list}"
add_library() {
    local library="${1}" how="${2}" path package
    # No command of these pipes stops reading early: with pipefail, the writer's SIGPIPE ends the build.
    path="$(ldconfig -p | awk -v name="${library}" '$1 == name && /x86-64/ && !found++ { print $(NF) }')"
    [[ -n "${path}" ]] || {
        echo "The build container has no ${library}"
        exit 1
    }
    package="$({ dpkg -S "${path}" 2> /dev/null || dpkg -S "$(realpath "${path}")" 2> /dev/null ||
        dpkg -S "${path#/usr}"; } | sed -n '1s/:.*//p')"
    cp -L "/usr/share/doc/${package}/copyright" "${stage}/licences/system/${package}.txt"
    printf '%-28s %-10s system/%s.txt\n' "${library}" "${how}" "${package}" >> "${list}"
}
for library in ${needed}; do
    add_library "${library}" linked
done
for library in "${opened[@]}"; do
    add_library "${library}" opened
done
for library in "${optional[@]}"; do
    add_library "${library}" optional
done
# Mesa draws where there is no driver of a card's maker.
cp /usr/share/doc/libgl1-mesa-dri/copyright "${stage}/licences/system/mesa.txt"
{
    echo
    echo "Mesa (the OpenGL and Vulkan drivers of most systems): system/mesa.txt"
    echo "The texts that these files refer to: system/common-licences"
} >> "${list}"
mkdir -p "${stage}/licences/system/common-licences"
for text in GPL-2 GPL-3 LGPL-2 LGPL-2.1 LGPL-3 Apache-2.0; do
    cp -L "/usr/share/common-licenses/${text}" "${stage}/licences/system/common-licences/${text}.txt"
done

cat > "${stage}/SOURCE.txt" << END
Source of this build

This program was built from commit ${commit}
of ${REPOSITORY} (${ORIGIN}).

Repository:  ${REPOSITORY}
Tag:         ${SOURCE_REF}
Commit:      ${commit}
Source:      ${REPOSITORY}/tree/${SOURCE_REF}
As a zip:    ${REPOSITORY}/archive/${commit}.zip

The program is under the Mozilla Public Licence 2.0 (the file LICENSE). What it is built from is
listed in LICENCES.html; the libraries of the system that it uses in licences/SYSTEM-LIBRARIES.txt;
the copyright notices of Rust's standard library in licences/COPYRIGHT-library.html.

One file that code of the program is made from is under the GNU Lesser General Public License 2.1
or later: licences/wayland/blur.xml. The text of that licence is licences/LGPL-2.1.txt.

It is built without GStreamer, so it plays no audio or video, and no GStreamer file is here.

The file preck-shell (the script that starts the program) and this text are not from the tag; they
are from the release workflow's commit of the same repository (etc/ci/linux-release).
END

sed -e '/^#/d' -e "s/@VERSION@/${version}/g" /tools/README.txt > "${stage}/README.txt"

tar -C /tmp/stage --owner=0 --group=0 --numeric-owner --sort=name -czf "/out/${ASSET}.tar.gz" "${ASSET}"
(cd /out && sha256sum "${ASSET}.tar.gz" > "${ASSET}.tar.gz.sha256")
size="$(stat -c %s "/out/${ASSET}.tar.gz")"
echo "${ASSET}.tar.gz: ${size} bytes, SHA-256 $(cut -d ' ' -f 1 "/out/${ASSET}.tar.gz.sha256")"
[[ "${size}" -lt 2147483648 ]]
