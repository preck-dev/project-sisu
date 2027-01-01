#!/usr/bin/env bash

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# The trials behind docs/design/calls.md as a job by hand (docs/checks.md, "Jobs by hand"):
# on Linux part 1 is the sound programs and part 2 the encoders and the VP8 decoder; on Windows
# the encoders and the decoder.

set -o errexit
set -o nounset
set -o pipefail

cd "$(dirname "$0")"
results=${JOB_RESULTS}
trouble=0
[[ -f Cargo.lock ]] || cargo generate-lockfile
cp Cargo.lock "${results}/"
clip=https://media.xiph.org/video/derf/y4m/FourPeople_1280x720_60.y4m
speech=../../../../tests/wpt/tests/media/speech.wav
bin=${CARGO_TARGET_DIR:-target}/release
grep -m1 'model name' /proc/cpuinfo || true

if [[ "${JOB_SYSTEM}" == windows ]]; then
    cargo build --release --locked -p trial-encoders
    cp "${bin}/video-trial.exe" "${bin}/opus-trial.exe" "${speech}" "${results}/"
    "${bin}/opus-trial.exe" "${speech}" 2>&1 | tee "${results}/opus.md"
    # Eight seconds and a little of the clip, which has 60 pictures a second.
    curl -sSfL -r 0-670000000 -o clip.y4m "${clip}"
    mkdir -p "${results}/streams"
    for round in 1 2 3; do
        echo "round ${round}"
        "${bin}/video-trial.exe" clip.y4m "${results}/streams" 2>&1 || echo FAILED
    done | tee "${results}/video.md"
    "${bin}/vp8-trial.exe" "${results}/streams/vp8-encoder.vp8.ivf" 2>&1 | tee "${results}/vp8.md"
    if grep -q FAILED "${results}/video.md"; then
        exit 1
    fi
    exit 0
fi

if [[ "${JOB_PART}" == 1 ]]; then
    ./sound.sh 20 2>&1 | tee "${results}/sound.txt" || trouble=1
    cp ./*.tree "${results}/" || trouble=1
    exit "${trouble}"
fi

sudo apt-get install -y -q nasm ffmpeg > apt.log 2>&1 || { tail -5 apt.log; exit 1; }
cargo build --release --locked -p trial-encoders --features reference
"${bin}/opus-trial" "${speech}" 2>&1 | tee "${results}/opus.md"
curl -sSfL -r 0-670000000 -o clip60.y4m "${clip}"
# The same pictures for everybody: every second one, 8 seconds. The clip is cut off in the middle
# of a picture, which ffmpeg may call an error after it has written what was asked for.
ffmpeg -v error -i clip60.y4m -vf "select='not(mod(n,2))',setpts=N/30/TB" -r 30 -frames:v 240 -pix_fmt yuv420p clip.y4m || true
[[ -s clip.y4m ]]
# Nearly without loss and small, for computers that the clip cannot be sent to.
ffmpeg -v error -i clip.y4m -c:v libx264 -crf 16 -bf 0 -profile:v main "${results}/clip.h264"
mkdir -p streams asm
"${bin}/video-trial" clip.y4m streams 2>&1 | tee "${results}/video.md"
if cargo build --release --locked -p trial-encoders --features asm; then
    "${bin}/video-trial" clip.y4m asm av1e 2>&1 | tee "${results}/video-asm.md"
else
    trouble=1
fi

# Encoders in C, to compare with: the processor time is that of the whole ffmpeg. One that fails
# is named and does not end the job.
reference() {
    local name=$1 times
    shift
    if ffmpeg -hide_banner -nostats -benchmark -i clip.y4m "$@" -b:v 1500k -y "streams/${name}" > "${name}.log" 2>&1; then
        times=$(grep -oE 'utime=[0-9.]+s stime=[0-9.]+s rtime=[0-9.]+s' "${name}.log" | tail -1) || times="no times"
        echo "${name}: ${times} for 8 s" | tee -a "${results}/reference.txt"
    else
        tail -3 "${name}.log"
        rm -f "streams/${name}"
        echo "${name}: ffmpeg FAILED" | tee -a "${results}/reference.txt"
    fi
}
reference libvpx-1-thread.ivf -c:v libvpx -deadline realtime -cpu-used 8 -lag-in-frames 0 -threads 1 -g 3000
reference libaom-1-thread.ivf -c:v libaom-av1 -usage realtime -cpu-used 8 -threads 1 -g 3000
reference svt-av1.ivf -c:v libsvtav1 -preset 12 -svtav1-params pred-struct=1 -g 3000
reference x264-1-thread.h264 -c:v libx264 -preset veryfast -tune zerolatency -profile:v baseline -threads 1 -g 3000

for file in streams/* asm/*; do
    [[ -f "${file}" ]] || continue
    ffmpeg -hide_banner -nostats -r 30 -i "${file}" -i clip.y4m -lavfi '[0:v][1:v]psnr' -f null - > psnr.log 2>&1 || true
    likeness=$(grep -m1 -oE 'PSNR y:([0-9.]+|inf)' psnr.log) || likeness="not compared"
    echo "${file}: $(stat -c %s "${file}") bytes, ${likeness}" | tee -a "${results}/likeness.txt"
done

# The VP8 decoder in Rust: its time, and whether it gives the same bytes as ffmpeg's own decoder.
for file in streams/vp8-encoder.vp8.ivf streams/libvpx-1-thread.ivf; do
    [[ -f "${file}" ]] || continue
    "${bin}/vp8-trial" "${file}" ours.yuv
    ffmpeg -v error -c:v vp8 -i "${file}" -vsync passthrough -f rawvideo -pix_fmt yuv420p -y theirs.yuv
    if cmp ours.yuv theirs.yuv; then
        echo "${file}: the same $(stat -c %s ours.yuv) bytes as from ffmpeg's decoder"
    else
        echo "${file}: NOT the same as from ffmpeg's decoder"
    fi
done 2>&1 | tee "${results}/vp8.md" || trouble=1

cargo tree --locked -p trial-encoders -e normal --prefix none | sort -u > "${results}/encoders.tree"
exit "${trouble}"
