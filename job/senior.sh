#!/usr/bin/env bash
# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# The mute of a web view that shares its content process: constellation tests, clippy, the page
# test into a null sink, and two mutants.
export OUT="${OUT:-${JOB_RESULTS:?}}"
say() { echo "$*" | tee -a "${OUT}/summary.md"; }
part() { grep -E "$1" -A6 "$2" | head -40 >>"${OUT}/summary.md"; }

sudo apt-get update >/dev/null
sudo apt-get install -y --no-install-recommends libasound2-dev libasound2-plugins pulseaudio pulseaudio-utils >"${OUT}/apt.txt" 2>&1
say "apt: $?"
pulseaudio --start --exit-idle-time=-1 >>"${OUT}/pulse.txt" 2>&1
pactl load-module module-null-sink sink_name=null >/dev/null
pactl set-default-sink null
say "sound server: $?"

cargo test --locked -p servo-constellation --features multiprocess content_sound >"${OUT}/constellation.txt" 2>&1
say "constellation tests: $?"
part '^test |^test result: ok. [1-9]|^error|panicked' "${OUT}/constellation.txt"
cargo clippy --locked -p servo-constellation -p servo-script -p servo-media-rust --features servo-constellation/multiprocess --all-targets >"${OUT}/clippy.txt" 2>&1
say "clippy constellation, script, media: $?"
part '^error|--> components/(constellation|script|shared|media)/' "${OUT}/clippy.txt"
cargo test --locked -p servo-media-rust >"${OUT}/backend.txt" 2>&1
say "backend tests: $?"
part '^test result|FAILED|panicked|^error' "${OUT}/backend.txt"

page() {
    timeout 900 cargo test --locked -p servo --features media-rust --test multiprocess -- \
        test_content_sound_of_one_web_view_is_muted_alone >"${OUT}/$1.txt" 2>&1
    say "page test ($1): $?"
    part '^error|panicked|assertion|^test ' "${OUT}/$1.txt"
}
page as-is

file=components/script/event_loop/script_thread.rs
cp "${file}" /tmp/script_thread.orig
sed -i 's/media\.mute(&context, muted);/let _ = (media, context, muted);/' "${file}"
say "mutant: the page's process does not mute ($(git diff --stat "${file}" | tail -1))"
page mutant-process
cp /tmp/script_thread.orig "${file}"
touch "${file}"

file=components/constellation/content_sound.rs
cp "${file}" /tmp/content_sound.orig
sed -i 's/filter(|web_view| is_open(\*web_view))/filter(|web_view| true || is_open(*web_view))/' "${file}"
say "mutant: a closed web view counts ($(git diff --stat "${file}" | tail -1))"
cargo test --locked -p servo-constellation --features multiprocess content_sound >"${OUT}/mutant-closed.txt" 2>&1
say "constellation tests: $?"
part 'FAILED|panicked' "${OUT}/mutant-closed.txt"
cp /tmp/content_sound.orig "${file}"
cat "${OUT}/summary.md"
