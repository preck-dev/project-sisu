#!/bin/bash
# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# The trials behind docs/design/calls.md as a job by hand (docs/checks.md, "Jobs by hand"):
# on Linux part 1 is the sound programs and part 2 the encoders; on Windows the encoders.
set -u
cd "$(dirname "$0")"
results=$JOB_RESULTS
trouble=0
[ -f Cargo.lock ] || cargo generate-lockfile
cp Cargo.lock "$results/"
clip=https://media.xiph.org/video/derf/y4m/FourPeople_1280x720_60.y4m
speech=../../../../tests/wpt/tests/media/speech.wav

if [ "$JOB_SYSTEM" = windows ]; then
    cat /proc/cpuinfo | grep -m1 'model name'
    cargo build --release --locked -p trial-encoders || exit 1
    bin=${CARGO_TARGET_DIR:-target}/release
    cp "$bin/video-trial.exe" "$bin/opus-trial.exe" "$speech" "$results/"
    "$bin/opus-trial.exe" "$speech" 2>&1 | tee "$results/opus.md"
    # Eight seconds and a little of the clip, which has 60 pictures a second.
    curl -sSfL -r 0-670000000 -o clip.y4m "$clip" || exit 1
    mkdir -p "$results/streams"
    for round in 1 2 3; do
        echo "round $round"
        "$bin/video-trial.exe" clip.y4m "$results/streams" 2>&1 || echo FAILED
    done | tee "$results/video.md"
    ! grep -q FAILED "$results/video.md"
    exit
fi

grep -m1 'model name' /proc/cpuinfo
if [ "$JOB_PART" = 1 ]; then
    ./sound.sh 20 2>&1 | tee "$results/sound.txt"
    trouble=${PIPESTATUS[0]}
    cp ./*.tree "$results/"
    exit "$trouble"
fi

sudo apt-get install -y -q nasm ffmpeg > apt.log 2>&1 || { tail -5 apt.log; exit 1; }
cargo build --release --locked -p trial-encoders --features reference || exit 1
bin=${CARGO_TARGET_DIR:-target}/release
"$bin/opus-trial" "$speech" 2>&1 | tee "$results/opus.md"
curl -sSfL -r 0-670000000 -o clip60.y4m "$clip" || exit 1
# The same pictures for everybody: every second one, 8 seconds.
ffmpeg -v error -i clip60.y4m -vf "select='not(mod(n,2))',setpts=N/30/TB" -r 30 -frames:v 240 -pix_fmt yuv420p clip.y4m
# Nearly without loss and small, for computers that the clip cannot be sent to.
ffmpeg -v error -i clip.y4m -c:v libx264 -crf 16 -bf 0 -profile:v main "$results/clip.h264"
mkdir -p streams asm
"$bin/video-trial" clip.y4m streams 2>&1 | tee "$results/video.md"
cargo build --release --locked -p trial-encoders --features asm || trouble=1
"$bin/video-trial" clip.y4m asm av1e 2>&1 | tee "$results/video-asm.md"

# Encoders in C, to compare with: the processor time is that of the whole ffmpeg.
reference() {
    name=$1; shift
    ffmpeg -hide_banner -nostats -benchmark -i clip.y4m "$@" -b:v 1500k -y "streams/$name" > "$name.log" 2>&1 || tail -3 "$name.log"
    echo "$name: $(grep -oE 'utime=[0-9.]+s stime=[0-9.]+s rtime=[0-9.]+s' "$name.log" | tail -1) for 8 s" | tee -a "$results/reference.txt"
}
reference libvpx-1-thread.ivf -c:v libvpx -deadline realtime -cpu-used 8 -lag-in-frames 0 -threads 1 -g 3000
reference libaom-1-thread.ivf -c:v libaom-av1 -usage realtime -cpu-used 8 -threads 1 -g 3000
reference svt-av1.ivf -c:v libsvtav1 -preset 12 -svtav1-params pred-struct=1 -g 3000
reference x264-1-thread.h264 -c:v libx264 -preset veryfast -tune zerolatency -profile:v baseline -threads 1 -g 3000

for folder in streams asm; do
    for file in "$folder"/*; do
        likeness=$(ffmpeg -hide_banner -nostats -r 30 -i "$file" -i clip.y4m -lavfi '[0:v][1:v]psnr' -f null - 2>&1 | grep -oE 'PSNR y:[0-9.]+|inf' | head -1)
        echo "$file: $(stat -c %s "$file") bytes, $likeness" | tee -a "$results/likeness.txt"
    done
done
cargo tree --locked -p trial-encoders -e normal --prefix none | sort -u > "$results/encoders.tree"
exit "$trouble"
