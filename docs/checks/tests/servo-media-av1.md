<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Tests of `servo-media-av1`

The `cargo test` steps of this crate in the two build workflows, one row for each command, in alphabetical order of the command. The rules of these tables: [Tests of each crate](../../checks.md#tests-of-each-crate).

| Command | Runs on | What it is |
| --- | --- | --- |
| `cargo test -p servo-media-av1 --features media-video-in-page-process` | Linux, Windows | The AV1 decoder gives, from MP4 and WebM, the pictures that FFmpeg gives, 8 and 10 bit. Pictures in AVIF: transparency, turned, mirrored and cropped ones, the first of a moving one, the limits, damaged files. Without the feature the crate is empty, so `./mach test-unit` has nothing of it; the step installs NASM where it is missing. |
