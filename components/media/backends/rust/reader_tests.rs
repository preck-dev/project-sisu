// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! MP4 and WebM files, read. The files in `testdata` are one second of FFmpeg's test picture,
//! 64 by 64, 12 pictures a second, a key frame at every fourth.

use std::io::Cursor;

use symphonia::core::codecs::CodecParameters;
use symphonia::core::codecs::video::VideoCodecId;
use symphonia::core::codecs::video::well_known::{
    CODEC_ID_AV1, CODEC_ID_H264, CODEC_ID_VP8, CODEC_ID_VP9,
};

use super::{PACKET_LIMIT, Reader};
use crate::mp4;

const AV1_WEBM: &[u8] = include_bytes!("testdata/av1.webm");
const AV1_MP4: &[u8] = include_bytes!("testdata/av1.mp4");
const VP9_WEBM: &[u8] = include_bytes!("testdata/vp9.webm");
const VP9_MP4: &[u8] = include_bytes!("testdata/vp9.mp4");
const VP8_WEBM: &[u8] = include_bytes!("testdata/vp8.webm");
const H264_MP4: &[u8] = include_bytes!("testdata/h264.mp4");

fn open(file: &[u8]) -> symphonia::core::errors::Result<Reader> {
    Reader::open(Box::new(Cursor::new(file.to_vec())))
}

/// The codec and size of the only track, and the times and key flags of its packets.
fn read(file: &[u8]) -> (VideoCodecId, u16, u16, Vec<(f64, bool)>) {
    let mut reader = open(file).expect("the file is not opened");
    let Some(CodecParameters::Video(video)) = reader.tracks()[0].codec_params.clone() else {
        panic!("no video track");
    };
    let mut packets = Vec::new();
    while let Some(read) = reader.next_packet().expect("a packet is not read") {
        packets.push((read.time.expect("no time"), read.key));
    }
    (
        video.codec,
        video.width.expect("no width"),
        video.height.expect("no height"),
        packets,
    )
}

#[test]
fn test_mp4_and_webm_give_video_packets_with_times_and_key_frames() {
    for (file, codec) in [
        (AV1_WEBM, CODEC_ID_AV1),
        (AV1_MP4, CODEC_ID_AV1),
        (VP9_WEBM, CODEC_ID_VP9),
        (VP9_MP4, CODEC_ID_VP9),
        (VP8_WEBM, CODEC_ID_VP8),
        (H264_MP4, CODEC_ID_H264),
    ] {
        let (found, width, height, packets) = read(file);
        assert_eq!((found, width, height), (codec, 64, 64));
        assert_eq!(packets.len(), 12, "{codec}");
        for (index, (time, key)) in packets.into_iter().enumerate() {
            assert!((time - index as f64 / 12.).abs() < 0.002, "{codec} {time}");
            assert_eq!(key, index % 4 == 0, "{codec}, packet {index}");
        }
    }
}

/// Reads until the file ends or fails. It must do one of the two.
fn read_to_the_end(file: &[u8]) {
    let Ok(mut reader) = open(file) else {
        return;
    };
    for _ in 0..1000 {
        match reader.next_packet() {
            Ok(Some(_)) => {},
            Ok(None) | Err(_) => return,
        }
    }
    panic!("a short file gave 1000 packets");
}

#[test]
fn test_mp4_and_webm_that_break_off_or_lie_end() {
    for file in [AV1_WEBM, AV1_MP4, VP9_WEBM, VP9_MP4, VP8_WEBM, H264_MP4] {
        for length in (0..file.len()).step_by(7) {
            read_to_the_end(&file[..length]);
        }
        // Every byte of the headers in turn says the largest that it can.
        for at in 0..file.len().min(1200) {
            let mut lying = file.to_vec();
            let end = (at + 4).min(lying.len());
            lying[at..end].fill(0xff);
            read_to_the_end(&lying);
        }
    }
}

const LIVE_WEBM: &[u8] = include_bytes!("testdata/live.webm");

/// `av1.mp4` with a first sample of `size` bytes.
fn mp4_with_a_sample_of(size: usize) -> Vec<u8> {
    let mut file = AV1_MP4.to_vec();
    let table = file
        .windows(4)
        .position(|name| name == b"stsz")
        .expect("no table of sizes");
    // The name, the version, the size of all samples if it is one, and their number.
    let first = table + 16;
    file[first..first + 4].copy_from_slice(&(size as u32).to_be_bytes());
    file.resize(file.len() + size, 0);
    file
}

/// `live.webm`, which names no length for the whole, with one more cluster: a block of `size`
/// bytes for the first track.
fn webm_with_a_block_of(size: usize) -> Vec<u8> {
    let mut file = LIVE_WEBM.to_vec();
    // A cluster of unknown length, and its time.
    file.extend_from_slice(&[
        0x1f, 0x43, 0xb6, 0x75, 0x01, 255, 255, 255, 255, 255, 255, 255,
    ]);
    file.extend_from_slice(&[0xe7, 0x82, 0x40, 0x00]);
    // A simple block: its length in 8 bytes, the track, the time, the flags.
    file.push(0xa3);
    file.extend_from_slice(&(1u64 << 56 | (size as u64 + 4)).to_be_bytes());
    file.extend_from_slice(&[0x81, 0x00, 0x00, 0x80]);
    file.resize(file.len() + size, 0);
    file
}

/// The size of the largest packet, and the error that ended the reading, if one did.
fn largest_packet(file: &[u8]) -> (usize, Option<String>) {
    let mut reader = open(file).expect("the file is not opened");
    let mut largest = 0;
    loop {
        match reader.next_packet() {
            Ok(Some(read)) => largest = largest.max(read.packet.data.len()),
            Ok(None) => return (largest, None),
            Err(error) => return (largest, Some(error.to_string())),
        }
    }
}

#[test]
fn test_one_packet_has_a_limit() {
    let refused = |end: &Option<String>| {
        end.as_ref()
            .is_some_and(|error| error.contains("larger than the limit"))
    };
    for file in [mp4_with_a_sample_of, webm_with_a_block_of] {
        let large = PACKET_LIMIT - 1024 * 1024;
        // A WebM cluster of unknown length has no clean end, so only the limit is asked about.
        let (largest, end) = largest_packet(&file(large));
        assert!(largest == large && !refused(&end), "{largest} {end:?}");
        let (largest, end) = largest_packet(&file(PACKET_LIMIT + 1024 * 1024));
        assert!(largest < 1024 * 1024 && refused(&end), "{largest} {end:?}");
    }
}

/// Symphonia gets the source after the codecs were looked for, and must get it from the start.
#[test]
fn test_the_look_for_the_codecs_leaves_the_source_where_it_was() {
    for file in [AV1_MP4, VP9_MP4, H264_MP4, AV1_WEBM] {
        let mut source = Cursor::new(file.to_vec());
        mp4::video_codecs(&mut source).expect("the source is not read");
        assert_eq!(source.position(), 0);
    }
}
