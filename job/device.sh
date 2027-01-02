#!/usr/bin/env bash
# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# The output device of the Rust media backend: tests, clippy, licences, mutants, and pages that
# play into a sound server with a null sink, which is recorded.
export OUT="${OUT:-${JOB_RESULTS:?}}"
say() { echo "$*" | tee -a "${OUT}/summary.md"; }
tail_of() { say '```'; tail -n "$2" "$1" >>"${OUT}/summary.md"; say '```'; }

sudo apt-get update >/dev/null
sudo apt-get install -y --no-install-recommends libasound2-dev libasound2-plugins pulseaudio pulseaudio-utils >"${OUT}/apt.txt" 2>&1
say "apt: $?"

# The new entries of Cargo.lock, and nothing else.
cargo metadata --format-version 1 >/dev/null 2>"${OUT}/lock.txt"
say "lock: $?"
git diff Cargo.lock >"${OUT}/lock.patch"
say "lines of Cargo.lock: $(grep -c '^[+-][^+-]' "${OUT}/lock.patch")"

cargo test --locked -p servo-media-rust >"${OUT}/test.txt" 2>&1
say "test: $?"
grep -E '^test result|FAILED|panicked|^error' -A3 "${OUT}/test.txt" | head -60 | tee -a "${OUT}/summary.md"
cargo clippy --locked -p servo-media-rust --all-targets -- --deny warnings >"${OUT}/clippy.txt" 2>&1
say "clippy: $?"
grep -E '^(error|warning)' -A9 "${OUT}/clippy.txt" | head -60 | tee -a "${OUT}/summary.md"

python3 job/mutants.py

# The tools of the Dependencies check, in its versions.
version() { grep -E "^ +$1:" .github/workflows/dependencies.yml | head -1 | awk '{print $2}' | tr -d '"'; }
tools="$(mktemp -d)"
about="$(version CARGO_ABOUT_VERSION)"
deny="$(version CARGO_DENY_VERSION)"
curl -fsSL "https://github.com/EmbarkStudios/cargo-about/releases/download/${about}/cargo-about-${about}-x86_64-unknown-linux-musl.tar.gz" |
    tar -xz -C "${tools}" --strip-components=1
curl -fsSL "https://github.com/EmbarkStudios/cargo-deny/releases/download/${deny}/cargo-deny-${deny}-x86_64-unknown-linux-musl.tar.gz" |
    tar -xz -C "${tools}" --strip-components=1
export PATH="${tools}:${PATH}"
cargo deny --locked --all-features check >"${OUT}/deny.txt" 2>&1
say "cargo deny: $?"
tail_of "${OUT}/deny.txt" 8
python3 etc/ci/check_native_code.py >"${OUT}/native.txt" 2>&1
say "native code: $?"
tail_of "${OUT}/native.txt" 5
python3 etc/ci/licence_pages.py check >"${OUT}/pages.txt" 2>&1
say "licence pages: $?"
tail_of "${OUT}/pages.txt" 8

./mach build --media-stack rust >"${OUT}/build.txt" 2>&1
say "servoshell build: $?"
tail_of "${OUT}/build.txt" 3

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

n=0
for mode in "" "--multiprocess" "--multiprocess --sandbox"; do
    n=$((n + 1))
    parec -d null.monitor --rate=48000 --channels=2 --format=float32le >"${OUT}/rec${n}.raw" &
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
    grep -E 'PAGE|panic|sound' "${OUT}/page${n}.txt" | head -50 >>"${OUT}/summary.md"
    say '```'
done

# The device is taken away while a sound plays, and comes back.
timeout 60 target/debug/servoshell --headless "file://${site}/long.html" >"${OUT}/unplug.txt" 2>&1 &
browser=$!
for _ in $(seq 100); do grep -q 'PAGE at' "${OUT}/unplug.txt" && break; sleep 0.2; done
sleep 2
echo "autospawn = no" >"${HOME}/.config/pulse/client.conf"
pulseaudio --kill
say "sound server killed at $(grep -c 'PAGE at' "${OUT}/unplug.txt") reports"
sleep 4
server
parec -d null.monitor --rate=48000 --channels=2 --format=float32le >"${OUT}/back.raw" &
recorder=$!
sleep 10
say "streams on the new server: $(pactl list short sink-inputs | wc -l); after it is back: $(loud "${OUT}/back.raw")"
kill "${recorder}"
kill "${browser}" 2>/dev/null
say '```'
grep -E 'PAGE|panic|sound' "${OUT}/unplug.txt" | head -80 >>"${OUT}/summary.md"
say '```'
cat "${OUT}/summary.md"
