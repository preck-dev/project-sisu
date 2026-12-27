// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A small answer that unpacks to very much takes no more memory than the window and the buffers
//! (issue #1514). A program of its own: it reads the peak of the memory of the whole process, which
//! only Linux can set back. The allocator of the browser is linked in, so no other can count.

#![cfg(target_os = "linux")]

use std::convert::Infallible;

use bytes::Bytes;
use futures::{StreamExt, stream};
use http_body_util::{BodyExt, StreamBody};
use hyper::Response;
use hyper::body::Frame;
use hyper::header::CONTENT_ENCODING;
use net::test::Decoder;

/// The most memory that was resident since the peak was set back, in bytes.
fn peak() -> usize {
    let status = std::fs::read_to_string("/proc/self/status").expect("the status");
    let line = status
        .lines()
        .find_map(|line| line.strip_prefix("VmHWM:"))
        .expect("the peak");
    let kib = line.trim().trim_end_matches(" kB");
    kib.parse::<usize>().expect("a number") << 10
}

/// The only test of this program, so that nothing else takes memory while it measures.
#[test]
fn test_zstd_memory_stays_near_the_window() {
    const BLOCKS: usize = 2048;
    const BLOCK: usize = 128 << 10;
    // The largest window of HTTP, and blocks that repeat one byte 128 KiB times each.
    let mut frame = vec![0x28, 0xb5, 0x2f, 0xfd, 0, (23 - 10) << 3];
    for number in 1..=BLOCKS {
        let header = ((BLOCK as u32) << 3) | (1 << 1) | u32::from(number == BLOCKS);
        frame.extend_from_slice(&header.to_le_bytes()[..3]);
        frame.push(b'a');
    }
    assert!(frame.len() < 9000);

    let body = stream::iter([Ok::<_, Infallible>(Frame::data(Bytes::from(frame)))]);
    let response = Response::builder()
        .header(CONTENT_ENCODING, "zstd")
        .body(
            StreamBody::new(body)
                .map_err(|never| match never {})
                .boxed(),
        )
        .expect("a response");

    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .expect("a runtime");
    // Sets the peak of the resident memory back to what is resident now.
    std::fs::write("/proc/self/clear_refs", "5").expect("the peak to be set back");
    let before = peak();
    let mut output = Decoder::detect(response, false).into_body();
    let length = runtime.block_on(async {
        let mut length = 0;
        while let Some(piece) = output.next().await {
            length += piece.expect("no error").len();
        }
        length
    });
    let most = peak() - before;

    assert_eq!(length, BLOCKS * BLOCK);
    println!("most memory: {} KiB", most >> 10);
    assert!(most < 64 << 20, "{most} bytes for {length} of output");
}
