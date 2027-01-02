#!/usr/bin/env bash
# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# The sound of content processes: tests, clippy, mutants, and pages in servoshell that play into a
# sound server with a null sink, which is recorded. On Windows: the tests only.
export OUT="${OUT:-${JOB_RESULTS:?}}"
say() { echo "$*" | tee -a "${OUT}/summary.md"; }
tail_of() { say '```'; tail -n "$2" "$1" >>"${OUT}/summary.md"; say '```'; }
results() {
    say "$1: $2"
    say '```'
    grep -E '^test result|FAILED|panicked|^error' -A3 "${OUT}/$3" | head -60 >>"${OUT}/summary.md"
    say '```'
}
linux() { [[ "$(uname -s)" == Linux ]]; }

if linux; then
    sudo apt-get update >/dev/null
    sudo apt-get install -y --no-install-recommends libasound2-dev libasound2-plugins pulseaudio pulseaudio-utils >"${OUT}/apt.txt" 2>&1
    say "apt: $?"
fi

cargo metadata --format-version 1 >/dev/null 2>"${OUT}/lock.txt"
git diff Cargo.lock >"${OUT}/lock.patch"
say "lines of Cargo.lock that differ: $(grep -c '^[+-][^+-]' "${OUT}/lock.patch")"

cargo test --locked -p servo-media-rust >"${OUT}/test.txt" 2>&1
results "backend tests" $? test.txt
cargo test --locked -p preck-process >"${OUT}/process.txt" 2>&1
results "preck-process tests" $? process.txt
cargo clippy --locked -p servo-media-rust -p preck-process --all-targets -- --deny warnings >"${OUT}/clippy.txt" 2>&1
say "clippy: $?"
grep -E '^(error|warning)' -A9 "${OUT}/clippy.txt" | head -60 | tee -a "${OUT}/summary.md"
if ! linux; then
    cat "${OUT}/summary.md"
    exit 0
fi

python3 job/mutants5.py

./mach build --media-stack rust >"${OUT}/build.txt" 2>&1
say "servoshell build: $?"
grep -E '^(error|warning)' -A9 "${OUT}/build.txt" | head -60 | tee -a "${OUT}/summary.md"
tail_of "${OUT}/build.txt" 3

cargo test --locked -p servo-constellation --features multiprocess content_sound >"${OUT}/constellation.txt" 2>&1
results "constellation tests" $? constellation.txt

site="$(mktemp -d)"
cp job/page.html job/long.html tests/wpt/tests/media/sound_5.mp3 tests/wpt/tests/media/sound_5.oga tests/wpt/tests/webcodecs/sfx.flac "${site}/"
export RUST_LOG=warn
server() {
    pulseaudio --start --exit-idle-time=-1 >>"${OUT}/pulse.txt" 2>&1
    pactl load-module module-null-sink sink_name=null >/dev/null
    pactl set-default-sink null
}
server
say "sound server: $?"

# The seconds of a recording (48,000 frames of stereo f32 a second) that are not silent.
loud() { python3 -c 'import array,sys; a=array.array("f"); b=open(sys.argv[1],"rb").read(); a.frombytes(b[:len(b)//8*8]); print(f"{sum(1 for i in range(0,len(a),2) if abs(a[i])>0.001)/48000:.2f} s not silent of {len(a)/96000:.2f} s recorded")' "$1"; }
record() { parec -d null.monitor --rate=48000 --channels=2 --format=float32le >"$1" & }

n=0
for mode in "" "--multiprocess" "--multiprocess --sandbox"; do
    n=$((n + 1))
    record "${OUT}/rec${n}.raw"
    recorder=$!
    # shellcheck disable=SC2086
    timeout 90 target/debug/servoshell --headless ${mode} "file://${site}/page.html" >"${OUT}/page${n}.txt" 2>&1 &
    browser=$!
    streams=0
    while kill -0 "${browser}" 2>/dev/null; do
        count="$(pactl list short sink-inputs 2>/dev/null | wc -l)"
        ((count > streams)) && streams="${count}"
        grep -q 'PAGE done' "${OUT}/page${n}.txt" && break
        sleep 0.2
    done
    kill "${browser}" 2>/dev/null
    kill "${recorder}"
    wait "${browser}" "${recorder}" 2>/dev/null
    say "page ${mode:-one process}: streams on the device at most ${streams}; $(loud "${OUT}/rec${n}.raw")"
    say '```'
    grep -E 'PAGE|panic|sound|lockdown.*refused' "${OUT}/page${n}.txt" | head -40 >>"${OUT}/summary.md"
    say '```'
done

# A looped sound: the clock beside real time, and then its content process is killed.
for mode in "--multiprocess" "--multiprocess --sandbox"; do
    log="${OUT}/long${mode// /}.txt"
    # shellcheck disable=SC2086
    timeout 60 target/debug/servoshell --headless ${mode} "file://${site}/long.html" >"${log}" 2>&1 &
    browser=$!
    for _ in $(seq 100); do grep -q 'PAGE at' "${log}" && break; sleep 0.2; done
    sleep 2
    record "${OUT}/before.raw"
    recorder=$!
    sleep 8
    kill "${recorder}"
    say "looped ${mode}: $(loud "${OUT}/before.raw")"
    say '```'
    grep -E 'PAGE at' "${log}" | tail -n 3 >>"${OUT}/summary.md"
    say '```'
    children="$(pgrep -f -- 'servoshell --content-process' | wc -l)"
    pkill -KILL -f -- 'servoshell --content-process'
    sleep 1
    record "${OUT}/after.raw"
    recorder=$!
    sleep 4
    kill "${recorder}"
    alive=no
    kill -0 "${browser}" 2>/dev/null && alive=yes
    say "killed ${children} content process(es): $(loud "${OUT}/after.raw"); browser alive: ${alive}"
    kill "${browser}" 2>/dev/null
    wait "${browser}" "${recorder}" 2>/dev/null
done
cat "${OUT}/summary.md"
