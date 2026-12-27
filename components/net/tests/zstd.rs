// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the decoder of `Content-Encoding: zstd` gives for an answer (issue #1514).

use std::convert::Infallible;
use std::io;

use bytes::Bytes;
use futures::{FutureExt, Stream, StreamExt, stream};
use http_body_util::{BodyExt, StreamBody};
use hyper::Response;
use hyper::body::Frame;
use hyper::header::CONTENT_ENCODING;
use net::test::Decoder;

const TEXT: &[u8] = b"Zstandard in Rust, and the same words again: Zstandard in Rust.\n";

/// [`TEXT`] as `zstd -19 --check` (1.5.7) writes it: one compressed block and a checksum.
const TEXT_FRAME: &[u8] = &[
    0x28, 0xb5, 0x2f, 0xfd, 0x24, 0x40, 0x95, 0x01, 0x00, 0xf2, 0x42, 0x0a, 0x10, 0xc0, 0xeb, 0x80,
    0x08, 0x2f, 0xb2, 0xb1, 0x59, 0xce, 0x74, 0xf4, 0x70, 0xc1, 0x10, 0x72, 0x58, 0x40, 0x78, 0x24,
    0xba, 0xb9, 0xf5, 0x96, 0x6a, 0xc6, 0x74, 0x35, 0x9e, 0xf5, 0xe5, 0x1d, 0x56, 0x19, 0x71, 0x22,
    0xdf, 0xfa, 0xe5, 0x57, 0x4b, 0x01, 0x00, 0x85, 0xb3, 0x2a, 0x03, 0xe3, 0x02, 0x26, 0xcd,
];

/// The descriptor of a window of 8 MiB.
const WINDOW_8_MIB: u8 = (23 - 10) << 3;

/// The start of a frame that gives a window and no size of its content.
fn header(window: u8) -> Vec<u8> {
    vec![0x28, 0xb5, 0x2f, 0xfd, 0, window]
}

/// A block that repeats one byte.
fn repeated(length: u32, byte: u8, last: bool) -> [u8; 4] {
    let [a, b, c, _] = ((length << 3) | (1 << 1) | u32::from(last)).to_le_bytes();
    [a, b, c, byte]
}

fn decoded(
    body: impl Stream<Item = Bytes> + Send + Sync + 'static,
) -> impl Stream<Item = io::Result<Bytes>> + Unpin {
    let frames = body.map(|piece| Ok::<_, Infallible>(Frame::data(piece)));
    let response = Response::builder()
        .header(CONTENT_ENCODING, "zstd")
        .body(
            StreamBody::new(frames)
                .map_err(|never| match never {})
                .boxed(),
        )
        .expect("a response");
    Decoder::detect(response, false).into_body()
}

/// The whole answer for a body that arrives in these pieces.
fn answer(pieces: Vec<Vec<u8>>) -> io::Result<Vec<u8>> {
    let mut output = decoded(stream::iter(pieces.into_iter().map(Bytes::from)));
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .expect("a runtime");
    runtime.block_on(async {
        let mut all = Vec::new();
        while let Some(piece) = output.next().await {
            all.extend_from_slice(&piece?);
        }
        Ok(all)
    })
}

fn whole(body: &[u8]) -> io::Result<Vec<u8>> {
    answer(vec![body.to_vec()])
}

fn assert_refused(body: &[u8], what: &str) {
    match whole(body) {
        Err(error) => assert_eq!(error.kind(), io::ErrorKind::InvalidData, "{what}: {error}"),
        Ok(output) => panic!("{what} was taken, with {} bytes", output.len()),
    }
}

#[test]
fn test_zstd_frame_is_unpacked() {
    assert_eq!(whole(TEXT_FRAME).unwrap(), TEXT);
}

#[test]
fn test_zstd_wrong_checksum_is_an_error() {
    let mut frame = TEXT_FRAME.to_vec();
    *frame.last_mut().unwrap() ^= 1;
    assert_refused(&frame, "a wrong checksum");
}

#[test]
fn test_zstd_cut_off_frame_is_an_error() {
    // An empty body is no frame at all and no error: see below.
    for length in 1..TEXT_FRAME.len() {
        assert_refused(
            &TEXT_FRAME[..length],
            &format!("{length} bytes of the frame"),
        );
    }
}

#[test]
fn test_zstd_damaged_frame_is_an_error() {
    let mut frame = TEXT_FRAME.to_vec();
    // The kind of the block becomes the one that the format keeps for later.
    frame[6] |= 0b110;
    assert_refused(&frame, "a block of the reserved kind");

    let mut frame = TEXT_FRAME.to_vec();
    frame[0] ^= 1;
    assert_refused(&frame, "a wrong magic number");

    let mut frame = TEXT_FRAME.to_vec();
    frame[20] ^= 0x10;
    assert_refused(&frame, "a damaged block");
}

#[test]
fn test_zstd_only_the_first_of_several_frames_is_read() {
    let two = [TEXT_FRAME, TEXT_FRAME].concat();
    assert_eq!(whole(&two).unwrap(), TEXT);
    let and_noise = [TEXT_FRAME, b"no frame".as_slice()].concat();
    assert_eq!(whole(&and_noise).unwrap(), TEXT);
    // A skippable frame is the first frame, and it holds nothing.
    let skippable = [&[0x50, 0x2a, 0x4d, 0x18, 2, 0, 0, 0, 1, 2], TEXT_FRAME].concat();
    assert_eq!(whole(&skippable).unwrap(), b"");
}

#[test]
fn test_zstd_empty_body_and_empty_frame_give_nothing() {
    assert_eq!(answer(vec![]).unwrap(), b"");
    let empty = [header(WINDOW_8_MIB).as_slice(), &[1, 0, 0]].concat();
    assert_eq!(whole(&empty).unwrap(), b"");
}

#[test]
fn test_zstd_pieces_of_one_byte() {
    let pieces = TEXT_FRAME.iter().map(|byte| vec![*byte]).collect();
    assert_eq!(answer(pieces).unwrap(), TEXT);
}

#[test]
fn test_zstd_window_of_8_mib_is_taken_and_a_larger_one_refused() {
    let frame = |window| {
        let mut frame = header(window);
        frame.extend_from_slice(&repeated(3, b'a', true));
        frame
    };
    assert_eq!(whole(&frame(WINDOW_8_MIB)).unwrap(), b"aaa");
    // 9 MiB, the next size that the format can name.
    assert_refused(&frame(WINDOW_8_MIB + 1), "a window of 9 MiB");

    // A frame of one segment names the size of its content, which is its window.
    let mut single = vec![0x28, 0xb5, 0x2f, 0xfd, 0xa0];
    single.extend_from_slice(&((8_u32 << 20) + 1).to_le_bytes());
    single.extend_from_slice(&repeated(3, b'a', true));
    assert_refused(&single, "a segment of more than 8 MiB");
}

#[test]
fn test_zstd_output_is_given_out_before_the_server_goes_on() {
    let mut start = header(WINDOW_8_MIB);
    start.extend_from_slice(&repeated(128 << 10, b'a', false));
    let body = stream::iter([Bytes::from(start)]).chain(stream::pending());
    let mut output = decoded(body);
    let mut received = 0;
    // Until the decoder waits for the server, which says no more.
    while let Some(piece) = output.next().now_or_never() {
        received += piece.expect("more to come").expect("no error").len();
    }
    assert_eq!(received, 128 << 10);
}
