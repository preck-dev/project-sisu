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

use super::Reader;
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

/// Symphonia gets the source after the codecs were looked for, and must get it from the start.
#[test]
fn test_the_look_for_the_codecs_leaves_the_source_where_it_was() {
    for file in [AV1_MP4, VP9_MP4, H264_MP4, AV1_WEBM] {
        let mut source = Cursor::new(file.to_vec());
        mp4::video_codecs(&mut source).expect("the source is not read");
        assert_eq!(source.position(), 0);
    }
}
