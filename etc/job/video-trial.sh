#!/usr/bin/env bash

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# The trial of video decoders (issue #2698, docs/design/media-rust.md): builds one
# program for each decoder, makes the clips and checks that each program decodes them. The
# results hold a folder `bundle` with the programs, the clips and `run.cmd`, which measures
# them on a Windows computer. Run on Windows, by hand: `gh workflow run job.yml ... -f
# script=etc/job/video-trial.sh -f system=windows` (docs/checks.md, "Jobs by hand").
#
# The clips are cut from Big Buck Bunny (c) Blender Foundation, CC BY 3.0,
# https://peach.blender.org/.

set -o errexit
set -o nounset
set -o pipefail

out="${JOB_RESULTS}"
bundle="${out}/bundle"
probe=docs/design/media-rust/probe
mkdir -p "${bundle}"

choco install --no-progress -y ffmpeg nasm >"${out}/choco.log"
export PATH="/c/Program Files/NASM:/c/ProgramData/chocolatey/bin:${PATH}"

# The clips: 30 s, 1920x1080, at 60 and at 30 pictures a second.
work="$(mktemp -d)"
curl --proto '=https' -fsSL --retry 3 -o "${work}/film.zip" \
    https://download.blender.org/demo/movies/BBB/bbb_sunflower_1080p_60fps_normal.mp4.zip
# Git's bash on GitHub's Windows machines has no unzip; 7-Zip is installed there.
7z x -y -o"$(cygpath -w "${work}")" "${work}/film.zip" >"${out}/unzip.log"
film="${work}/bbb_sunflower_1080p_60fps_normal.mp4"

clip() { # RATE NAME ENCODER-ARGUMENTS...
    local rate="$1" name="$2"
    shift 2
    ffmpeg -hide_banner -loglevel error -y -ss 120 -t 30 -i "${film}" -an -r "${rate}" \
        -pix_fmt yuv420p -g "$((rate * 2))" "$@" "${bundle}/${name}"
}
# Which encoder of AV1 the installed ffmpeg has differs; libaom is the slower one.
ffmpeg -hide_banner -encoders >"${out}/encoders.txt"
if grep -qw libsvtav1 "${out}/encoders.txt"; then
    av1_encoder=(libsvtav1 -preset 8)
elif grep -qw libaom-av1 "${out}/encoders.txt"; then
    av1_encoder=(libaom-av1 -cpu-used 6 -row-mt 1 -tiles 2x2)
else
    echo "This ffmpeg has no encoder of AV1" >&2
    exit 1
fi
echo "AV1 clips encoded by ${av1_encoder[0]}" >>"${out}/builds.txt"
for rate in 60 30; do
    if [[ "${rate}" = 60 ]]; then av1=4500k vp9=6000k avc=9000k; else av1=3000k vp9=4000k avc=6000k; fi
    clip "${rate}" "av1-${rate}.ivf" -c:v "${av1_encoder[@]}" -b:v "${av1}"
    clip "${rate}" "vp9-${rate}.ivf" -c:v libvpx-vp9 -deadline good -cpu-used 4 -row-mt 1 \
        -tile-columns 2 -b:v "${vp9}"
    clip "${rate}" "h264-${rate}.mp4" -c:v libx264 -preset medium -profile:v high -b:v "${avc}"
    # The same AV1 and VP9 pictures in MP4, for the system's decoders.
    for format in av1 vp9; do
        ffmpeg -hide_banner -loglevel error -y -i "${bundle}/${format}-${rate}.ivf" -c copy \
            "${bundle}/${format}-${rate}.mp4"
    done
done
ffmpeg -version | head -n 1 >"${out}/versions.txt"
rustc --version >>"${out}/versions.txt"
nasm -v >>"${out}/versions.txt"

# The programs. The runtime of C is linked in, so that they need nothing on the computer.
export RUSTFLAGS="-C target-feature=+crt-static"
decoders="rav1d rav1d-asm rusty-av1d rusty-av1d-asm rusty-vp9 vp9-mt filmcraft-vp9 vp9dec mf"
built=""
for decoder in ${decoders}; do
    started="${SECONDS}"
    if cargo build --release --manifest-path "${probe}/Cargo.toml" --features "${decoder}" \
        >"${out}/build-${decoder}.log" 2>&1; then
        cp "${CARGO_TARGET_DIR:-${probe}/target}/release/video-trial.exe" "${bundle}/${decoder}.exe"
        echo "${decoder}: built in $((SECONDS - started)) s, $(stat -c %s "${bundle}/${decoder}.exe") bytes" \
            >>"${out}/builds.txt"
        built="${built} ${decoder}"
    else
        echo "${decoder}: the build FAILED" >>"${out}/builds.txt"
        tail -n 30 "${out}/build-${decoder}.log"
    fi
done
cp "${probe}/Cargo.lock" "${out}/Cargo.lock"
cat "${out}/builds.txt"

# Which program reads which clip.
runs() { # prints: DECODER CLIP [d3d]
    for rate in 60 30; do
        for decoder in rav1d-asm rusty-av1d-asm rav1d rusty-av1d; do
            echo "${decoder} av1-${rate}.ivf"
        done
        for decoder in rusty-vp9 vp9-mt filmcraft-vp9 vp9dec; do
            echo "${decoder} vp9-${rate}.ivf"
        done
        for format in h264 vp9 av1; do
            echo "mf ${format}-${rate}.mp4"
            echo "mf ${format}-${rate}.mp4 d3d"
        done
    done
}

# A check on this machine, which has no graphics card: the first 120 pictures and their sum.
# The decoders of one format must give the same sum.
while read -r decoder file card; do
    [[ -x "${bundle}/${decoder}.exe" ]] || continue
    [[ -z "${card}" ]] || continue
    result="$(timeout 300 "${bundle}/${decoder}.exe" "${bundle}/${file}" hash 120 || true)"
    echo "${decoder} ${file} ${result}" >>"${out}/check.txt"
done < <(runs)
cat "${out}/check.txt"

# What the computer with the card runs: `run.cmd full` or `run.cmd paced`, then `forward` or
# `backward` (the order of the runs, so that two rounds can be taken in turns).
{
    printf '@echo off\r\ncd /d "%%~dp0"\r\ngoto %%1-%%2\r\n'
    for order in forward backward; do
        list="$(runs)"
        [[ "${order}" = forward ]] || list="$(echo "${list}" | tac)"
        for mode in full paced; do
            printf ':%s-%s\r\n' "${mode}" "${order}"
            echo "${list}" | while read -r decoder file card; do
                rate="${file%.*}"
                rate="${rate##*-}"
                arguments="${mode}"
                [[ "${mode}" = full ]] || arguments="${mode} ${rate}"
                printf '<nul set /p="%s %s %s " & %s.exe %s %s %s || echo.\r\n' \
                    "${decoder}" "${file}" "${card:-cpu}" "${decoder}" "${file}" "${arguments}" "${card}"
            done
            printf 'goto :eof\r\n'
        done
    done
} >"${bundle}/run.cmd"

{
    echo "Programs built:${built}"
    echo '~~~'
    cat "${out}/builds.txt" "${out}/check.txt"
    echo '~~~'
} >"${out}/summary.md"
