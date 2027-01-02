// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The files are one second of FFmpeg's test picture, 64 by 64, 12 pictures a second, a key
//! frame at every fourth. `testdata` holds what FFmpeg decodes them to: AV1 says every bit of a
//! decoded picture, so the two must be the same.

use std::io::Cursor;

use servo_media_rust::reader::Reader;

use super::{Decoder, PIXEL_LIMIT, Picture};

const MP4: &[u8] = include_bytes!("../../backends/rust/testdata/av1.mp4");
const WEBM: &[u8] = include_bytes!("../../backends/rust/testdata/av1.webm");
const PICTURES: &[u8] = include_bytes!("testdata/av1.yuv");
const TEN_BIT: &[u8] = include_bytes!("testdata/ten-bit.webm");
const TEN_BIT_PICTURES: &[u8] = include_bytes!("testdata/ten-bit.yuv");

fn packets(file: &[u8]) -> Vec<Vec<u8>> {
    let mut reader = Reader::open(Box::new(Cursor::new(file.to_vec()))).expect("not opened");
    let mut packets = Vec::new();
    while let Some(read) = reader.next_packet().expect("a packet is not read") {
        packets.push(read.packet.data.to_vec());
    }
    packets
}

fn decode(decoder: &mut Decoder, packets: &[Vec<u8>]) -> Vec<Picture> {
    let mut pictures = Vec::new();
    for packet in packets {
        decoder
            .decode(packet, 0, &mut pictures)
            .expect("not decoded");
    }
    decoder.finish(&mut pictures).expect("not finished");
    pictures
}

fn bytes_of(pictures: &[Picture]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for picture in pictures {
        for plane in 0..3 {
            let (_, height) = picture.plane_size(plane).expect("no plane");
            for row in 0..height {
                bytes.extend_from_slice(picture.row(plane, row).expect("no row"));
            }
            assert!(picture.row(plane, height).is_none());
        }
    }
    bytes
}

#[test]
fn test_av1_from_mp4_and_webm_gives_the_pictures() {
    for (file, expected, depth) in [
        (MP4, PICTURES, 8),
        (WEBM, PICTURES, 8),
        (TEN_BIT, TEN_BIT_PICTURES, 10),
    ] {
        let pictures = decode(&mut Decoder::new().expect("no decoder"), &packets(file));
        assert_eq!(pictures.len(), 12);
        for picture in &pictures {
            assert_eq!((picture.width(), picture.height()), (64, 64));
            assert_eq!(picture.bit_depth(), depth);
        }
        assert!(bytes_of(&pictures) == expected, "the pictures differ");
    }
}

#[test]
fn test_a_reset_decoder_starts_anew_at_a_key_frame() {
    let packets = packets(WEBM);
    let mut decoder = Decoder::new().expect("no decoder");
    let mut pictures = Vec::new();
    for packet in &packets[..6] {
        decoder
            .decode(packet, 0, &mut pictures)
            .expect("not decoded");
    }
    decoder.reset();
    // The seventh picture is built on the ones before it, which are forgotten. An error and no
    // picture are both right.
    let mut without_key_frame = Vec::new();
    let _ = decoder.decode(&packets[6], 0, &mut without_key_frame);
    // A picture may come only when asked for once more.
    let _ = decoder.finish(&mut without_key_frame);
    assert!(without_key_frame.is_empty(), "the decoder was not reset");

    decoder.reset();
    let from_the_ninth = decode(&mut decoder, &packets[8..]);
    let size = PICTURES.len() / 12;
    assert!(
        bytes_of(&from_the_ninth) == PICTURES[8 * size..],
        "the pictures differ"
    );
}

#[test]
fn test_a_picture_with_too_many_pixels_is_refused() {
    const { assert!(PIXEL_LIMIT >= 7680 * 4320) };
    let mut decoder = Decoder::with_pixel_limit(64 * 64 - 1).expect("no decoder");
    let mut pictures = Vec::new();
    let refused = packets(WEBM)
        .iter()
        .any(|packet| decoder.decode(packet, 0, &mut pictures).is_err());
    assert!(refused && pictures.is_empty());
}

#[test]
fn test_broken_packets_end_in_an_error_or_nothing() {
    for packet in packets(WEBM) {
        let mut decoder = Decoder::new().expect("no decoder");
        let mut pictures = Vec::new();
        for length in [0, 1, packet.len() / 2] {
            let _ = decoder.decode(&packet[..length], 0, &mut pictures);
        }
        for at in 0..packet.len().min(24) {
            let mut lying = packet.clone();
            lying[at] = 0xff;
            let _ = decoder.decode(&lying, 0, &mut pictures);
        }
        let _ = decoder.finish(&mut pictures);
    }
}
