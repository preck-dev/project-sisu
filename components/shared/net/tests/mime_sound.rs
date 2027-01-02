// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! FLAC, and MP3 without an ID3 tag, are known by their first bytes (issue #2815).

use mime::{self, Mime};
use net_traits::LoadContext;
use net_traits::mime_classifier::{ApacheBugFlag, MimeClassifier, NoSniffFlag};

/// What the audio or video context makes of `data` that has no type of its own.
fn sniffed_as_sound(data: &[u8]) -> Mime {
    MimeClassifier::default().classify(
        LoadContext::AudioVideo,
        NoSniffFlag::Off,
        ApacheBugFlag::Off,
        &None,
        data,
    )
}

/// A frame header, zeros up to `size`, and the header again.
fn two_frames(header: [u8; 4], size: usize) -> Vec<u8> {
    let mut data = vec![0; size + 4];
    data[..4].copy_from_slice(&header);
    data[size..].copy_from_slice(&header);
    data
}

#[test]
fn test_sniff_flac() {
    for data in [
        &include_bytes!("../../../../tests/wpt/tests/webcodecs/sfx.flac")[..],
        include_bytes!("../../../../tests/wpt/tests/mimesniff/media/resources/flac.flac"),
    ] {
        assert_eq!(sniffed_as_sound(data).essence_str(), "audio/flac");
    }
    // STREAMINFO may be the only block.
    assert_eq!(
        sniffed_as_sound(b"fLaC\x80\0\0\x22").essence_str(),
        "audio/flac"
    );
    for data in [
        &b"fLaC is a format"[..],
        b"fLaC<!DOCTYPE html>",
        b"fLaC\x01\0\0\x22",
        b"fLaC\0\0\0\x23",
        b"fLaC\0\0\0",
        b"fLaC",
        b" fLaC\0\0\0\x22",
    ] {
        assert_eq!(
            sniffed_as_sound(data),
            mime::APPLICATION_OCTET_STREAM,
            "{data:?}"
        );
    }
}

#[test]
fn test_sniff_mp3_without_id3() {
    for data in [
        // MPEG 2, 24 kHz.
        &include_bytes!("../../../../tests/wpt/tests/media/sound_5.mp3")[..],
        // MPEG 1, 44.1 kHz.
        include_bytes!("../../../../tests/wpt/tests/media/sine440.mp3"),
    ] {
        assert_eq!(sniffed_as_sound(data).essence_str(), "audio/mpeg");
    }
    // Each version, with the size of its frame: 144 or 72, times the bit rate, by the sample
    // rate, and one byte of padding.
    for (header, size) in [
        // MPEG 1: 128 kbit/s at 44.1 kHz, then padded, then at 48 kHz.
        ([0xFF, 0xFB, 0x90, 0x00], 417),
        ([0xFF, 0xFB, 0x92, 0x00], 418),
        ([0xFF, 0xFB, 0x94, 0x00], 384),
        // The longest frames: MPEG 1 at 320 kbit/s and 32 kHz, MPEG 2.5 at 160 kbit/s and
        // 8 kHz.
        ([0xFF, 0xFB, 0xEA, 0x00], 1441),
        ([0xFF, 0xE3, 0xEA, 0x00], 1441),
        // MPEG 2: 64 kbit/s at 24 kHz.
        ([0xFF, 0xF3, 0x84, 0x00], 192),
        // MPEG 2.5: 8 kbit/s at 11.025 kHz.
        ([0xFF, 0xE3, 0x10, 0x00], 52),
    ] {
        let data = two_frames(header, size);
        assert_eq!(
            sniffed_as_sound(&data).essence_str(),
            "audio/mpeg",
            "{header:x?}"
        );
        // Cut short of the second header.
        assert_eq!(
            sniffed_as_sound(&data[..data.len() - 1]),
            mime::APPLICATION_OCTET_STREAM,
            "{header:x?}"
        );
        // The second frame is not where the first one ends.
        let mut moved = data.clone();
        moved.insert(4, 0);
        assert_eq!(
            sniffed_as_sound(&moved),
            mime::APPLICATION_OCTET_STREAM,
            "{header:x?}"
        );
    }
}

#[test]
fn test_sniff_mp3_takes_only_layer_3_frame_headers() {
    let good = [0xFF, 0xFB, 0x90, 0x00];
    for bad in [
        // The first sync byte, the second one.
        [0xFE, 0xFB, 0x90, 0x00],
        [0xFF, 0x1B, 0x90, 0x00],
        // The reserved version.
        [0xFF, 0xEB, 0x90, 0x00],
        // No layer, Layer II, Layer I.
        [0xFF, 0xF9, 0x90, 0x00],
        [0xFF, 0xFD, 0x90, 0x00],
        [0xFF, 0xFF, 0x90, 0x00],
        // The bit rate and the sample rate that there are not.
        [0xFF, 0xFB, 0xF0, 0x00],
        [0xFF, 0xFB, 0x9C, 0x00],
    ] {
        // As the first header and as the second.
        for (first, second) in [(bad, good), (good, bad)] {
            let mut data = two_frames(first, 417);
            data[417..].copy_from_slice(&second);
            assert_eq!(
                sniffed_as_sound(&data),
                mime::APPLICATION_OCTET_STREAM,
                "{first:x?} {second:x?}"
            );
        }
    }
    // The "free" bit rate says no size, with or without padding.
    for third in [0x00, 0x02] {
        let header = [0xFF, 0xFB, third, 0x00];
        for size in [0, 1] {
            let mut data = two_frames(header, 4);
            data[size..size + 4].copy_from_slice(&header);
            assert_eq!(sniffed_as_sound(&data), mime::APPLICATION_OCTET_STREAM);
        }
    }
    // A data file that begins with one good header.
    let mut data = vec![0x11; 2000];
    data[..4].copy_from_slice(&good);
    assert_eq!(sniffed_as_sound(&data), mime::APPLICATION_OCTET_STREAM);
}
