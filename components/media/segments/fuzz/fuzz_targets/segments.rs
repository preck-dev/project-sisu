/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Takes bytes through both segment readers. The first byte chooses the container and the size
//! of the pieces.

#![no_main]

use libfuzzer_sys::fuzz_target;
use servo_media_segments::{Container, Segment, SegmentReader};

fuzz_target!(|input: &[u8]| {
    let Some((&choice, bytes)) = input.split_first() else {
        return;
    };
    let container = if choice & 1 == 0 {
        Container::Mp4
    } else {
        Container::WebM
    };
    let mut reader = SegmentReader::new(container);
    let mut out = Vec::new();
    for piece in bytes.chunks(1 + usize::from(choice >> 1)) {
        if reader.append(piece, &mut out).is_err() {
            break;
        }
    }
    reader.flush(&mut out);
    let framed: usize = out
        .iter()
        .map(|segment| match segment {
            Segment::Frame(frame) => frame.data.len(),
            Segment::Init(_) => 0,
        })
        .sum();
    assert!(framed <= bytes.len());
});
