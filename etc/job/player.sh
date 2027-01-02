#!/usr/bin/env bash
# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
#
# The frame source of the player: the tests of the two crates and their Clippy, the
# media_source engine tests with the Rust media stack, and mutants of the new rules.
set -uo pipefail
OUT="${OUT:-$JOB_RESULTS}"
out="$OUT/result.txt"
: >"$out"
rust=components/media/backends/rust
segments=components/media/segments

say() { echo "$*" | tee -a "$out"; }
show() { grep -E 'test result|Summary|FAIL|FAILED|panicked|^error|^warning|left:|right:' -A3 "$1" | head -${2:-50} | tee -a "$out"; }

crates() { cargo test --locked -p servo-media-segments -p servo-media-rust >"$1" 2>&1; }
engine() { ./mach test-unit -p servo --media-stack rust media_source >"$1" 2>&1; }
export -f crates engine

mutant() { # name runner file sed-expression
    cp "$3" "$OUT/saved"
    sed -i "$4" "$3"
    if cmp -s "$OUT/saved" "$3"; then
        say "$1: DID NOT APPLY"
    else
        # `timeout` runs programs only, so the runner is called through a shell.
        timeout 1500 bash -c '"$0" "$1"' "$2" "$OUT/$1.log"
        local status=$?
        if [ "$status" = 0 ]; then
            say "$1: SURVIVED"
        else
            say "$1: exit $status: $(grep -E '^test .*FAILED|FAIL \[|^error(\[|:)' "$OUT/$1.log" | head -3 | tr '\n' ' ')"
        fi
    fi
    cp "$OUT/saved" "$3"
}

crates "$OUT/unit.log"
code=$?
say "unit: $code"
show "$OUT/unit.log"
cargo clippy --locked -p servo-media-segments -p servo-media-rust -p servo-media-player --all-targets -- -D warnings >"$OUT/clippy.log" 2>&1
say "crate clippy: $?"
show "$OUT/clippy.log" 40
if [ "$code" = 0 ]; then
    mutant hole crates $rust/frames.rs 's/(time <= reached\.saturating_add(GAP))/true/'
    mutant removed crates $rust/frames.rs 's/FrameChange::Removed(number) => self\.remove(number),/FrameChange::Removed(_) => {},/'
    mutant cut crates $rust/frames.rs 's/samples\.truncate(/let _ = (/'
    mutant seek-trim crates $rust/frames.rs 's/Some(to) => to\.max(time),/Some(_) => time,/'
    mutant one-track crates $rust/frames.rs 's/is_some_and(|held| held != track)/is_some_and(|_| false)/'
    mutant other-track crates $rust/frames.rs 's/filter(|_| self\.track == Some(track))/filter(|_| true)/'
    mutant open-again crates $rust/player.rs 's/state\.open_again();/let _ = state;/'
    mutant times crates $segments/buffer.rs 's/let (time, duration) = self\.list\.last_added();/let (time, duration) = (0., 0.);/'
    mutant replaced crates $segments/buffer.rs '/What the frame replaced comes before it/{n;d}'
    mutant long-duration crates $rust/player.rs 's/duration\.filter(|length| Duration::try_from_secs_f64(\*length)\.is_ok());/duration;/'
    mutant two-tracks crates $segments/buffer.rs 's/self\.sound()\.is_some_and(|track| track\.id == frame\.track)/true/'
    mutant dops crates $segments/mp4.rs 's/Codec::Opus => opus_head(data)\.unwrap_or_default(),/Codec::Opus => data.to_vec(),/'
    mutant long-head crates $rust/sound.rs 's/!(19\.\.=21 + 255)\.contains(&head\.len())/head.len() < 19/'
    mutant remove-track crates $rust/frames.rs 's/\*self = Self::default();/let _ = self;/'
fi

engine "$OUT/engine-rust.log\"
code=$?
say "engine, rust media: $code"
show "$OUT/engine-rust.log"
if [ "$code" = 0 ]; then
    mutant element-duration engine components/script/dom/html/embedded_content/htmlmediaelement.rs 's/Some(source) => source\.Duration(),/Some(_) => f64::INFINITY,/'
    mutant ended engine components/script/dom/media/mediasource.rs 's/element\.media_source_ended();/let _ = element;/'
    mutant sound engine components/script/dom/media/sourcebuffer.rs 's/element\.media_source_sound(cx, self\.track, sound);/let _ = sound;/'
fi
