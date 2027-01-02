#!/usr/bin/env bash
# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
#
# Where appended sound stops on its way to `loadedmetadata`: prints in the job's copy only.
set -uo pipefail
OUT="${OUT:-$JOB_RESULTS}"
element=components/script/dom/html/embedded_content/htmlmediaelement.rs
buffer=components/script/dom/media/sourcebuffer.rs

sed -i '/trace!("HTMLMediaElement event: {event:?}");/a eprintln!("P event {event:?}");' "$element"
sed -i '/pub(crate) fn media_source_sound(&self, cx: &mut JSContext, track: u32, sound: Track) {/a eprintln!("P sound {:?} head={} plays={}", sound.codec, sound.codec_data.len(), ServoMedia::get().plays_frames());' "$element"
sed -i 's/if let Some(Err(error)) = added {/eprintln!("P added {added:?}");\n        &/' "$element"
sed -i '/fn resource_selection_algorithm_failure_steps(&self, cx: &JSContext) {/a eprintln!("P selection failed");' "$element"
sed -i '/fn playback_error(&self, cx: &mut JSContext, error: &str) {/a eprintln!("P playback error {error}");' "$element"
sed -i 's/self\.tell_player_of_append(cx);/eprintln!("P append {result:?} element={}", source.element().is_some());\n        &/' "$buffer"
git diff --stat | tee "$OUT/result.txt"

./mach test-unit -p servo --media-stack rust --features=media-rust media_source >"$OUT/engine-rust.log" 2>&1
echo "engine: $?" | tee -a "$OUT/result.txt"
grep -E '^ *P |tests run|FAIL|^error' -A1 "$OUT/engine-rust.log" | head -150 | tee -a "$OUT/result.txt"
