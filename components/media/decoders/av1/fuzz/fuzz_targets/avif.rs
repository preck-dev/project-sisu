// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Takes bytes through the reader of AVIF and the AV1 decoder, as a page's picture goes.

#![no_main]

use libfuzzer_sys::fuzz_target;
use servo_media_av1::avif;

fuzz_target!(|input: &[u8]| {
    let Ok(picture) = avif::decode(input) else {
        return;
    };
    let pixels = u64::from(picture.width) * u64::from(picture.height);
    assert!(pixels > 0 && pixels <= 8192 * 4320);
    assert_eq!(picture.rgba.len() as u64, pixels * 4);
});
