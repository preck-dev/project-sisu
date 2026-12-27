// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Unpacks an answer with `Content-Encoding: zstd` with `mzstd`, in Rust (issue #1514). This is the
//! only place that names the crate, so that another decoder can take its place.
//!
//! One frame is read, as with the C library before: what follows it is neither unpacked nor read.
//! The most that is held is the window, the block that is being read and the caller's buffer.

use std::io;
use std::pin::Pin;

use futures::task::{Context, Poll};
use mzstd::{
    DecodeLimits, DecodeOperation, DecodeProgress, DecoderConfig, DecoderSessionOwned,
    DecoderStatus, Decompressor, FrameMode,
};
use tokio::io::{AsyncBufRead, AsyncRead, ReadBuf};

/// The largest window that HTTP allows, as a power of two: 8 MiB (RFC 9659).
const WINDOW_LOG: u8 = 23;

/// Reads a zstd frame from `R` and gives back what it holds.
pub(crate) struct ZstdReader<R> {
    reader: R,
    session: DecoderSessionOwned,
    /// The frame has ended and all of it was given out.
    finished: bool,
}

impl<R: AsyncBufRead + Unpin> ZstdReader<R> {
    pub(crate) fn new(reader: R) -> Self {
        let limits = DecodeLimits::DEFAULT
            .with_max_window_log(WINDOW_LOG)
            .expect("8 MiB is a window that the format has");
        let config = DecoderConfig::DEFAULT
            .with_frame_mode(FrameMode::Single)
            .with_limits(limits);
        Self {
            reader,
            session: Decompressor::new(config).into_session(),
            finished: false,
        }
    }
}

/// Hands `input` to the decoder, and `output` for what comes out.
fn step(
    session: &mut DecoderSessionOwned,
    input: &[u8],
    output: &mut ReadBuf<'_>,
) -> io::Result<DecodeProgress> {
    let progress = session
        .process(
            input,
            output.initialize_unfilled(),
            DecodeOperation::Process,
        )
        .map_err(|failure| io::Error::new(io::ErrorKind::InvalidData, failure.into_error()))?;
    output.advance(progress.produced);
    Ok(progress)
}

impl<R: AsyncBufRead + Unpin> AsyncRead for ZstdReader<R> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        output: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = &mut *self;
        while !this.finished && output.remaining() > 0 {
            // First what the decoder still holds: the server may send nothing more until
            // the page has seen it.
            let held = step(&mut this.session, &[], output)?;
            this.finished = held.status == DecoderStatus::Finished;
            if held.produced > 0 || this.finished {
                break;
            }
            let input = futures_core::ready!(Pin::new(&mut this.reader).poll_fill_buf(cx))?;
            if input.is_empty() {
                return Poll::Ready(Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "zstd frame did not finish",
                )));
            }
            let progress = step(&mut this.session, input, output)?;
            this.finished = progress.status == DecoderStatus::Finished;
            Pin::new(&mut this.reader).consume(progress.consumed);
            if progress.produced > 0 {
                break;
            }
        }
        Poll::Ready(Ok(()))
    }
}
