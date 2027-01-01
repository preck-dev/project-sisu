/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Adapted from an implementation in reqwest.

/*!
A non-blocking response decoder.

The decoder wraps a stream of bytes and produces a new stream of decompressed bytes.
The decompressed bytes aren't guaranteed to align to the compressed ones.

If the response is plaintext then no additional work is carried out.
Bytes are just passed along.

If the response is gzip, deflate or brotli then the bytes are decompressed.
*/

use std::error::Error;
use std::fmt;
use std::io::{self};
use std::pin::{Pin, pin};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use async_compression::tokio::bufread::{BrotliDecoder, GzipDecoder, ZlibDecoder};
use bytes::Bytes;
use futures::stream::Peekable;
use futures::task::{Context, Poll, Waker};
use futures::{Future, Stream};
use futures_util::StreamExt;
use headers::{ContentLength, HeaderMapExt};
use http_body_util::BodyExt;
use hyper::body::Body;
use hyper::header::{CONTENT_ENCODING, CONTENT_LENGTH, HeaderValue, TRANSFER_ENCODING};
use hyper::{Response, Version};
use net_traits::response::ContentCoding;
use parking_lot::Mutex;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio_util::codec::{BytesCodec, FramedRead};
use tokio_util::io::StreamReader;

use crate::connector::BoxedBody;
use crate::zstd_reader::ZstdReader;

pub const DECODER_BUFFER_SIZE: usize = 8192;

/// Marker wrapper for errors that originate from the network body stream
#[derive(Debug)]
pub struct BodyStreamError(pub Box<dyn Error + Send + Sync>);

impl fmt::Display for BodyStreamError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl Error for BodyStreamError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        Some(self.0.as_ref())
    }
}

/// An extension of the response that [`Decoder::detect`] returns. It is set when the body has
/// ended and nothing shows whether it was whole: it had neither a length nor chunks, and the
/// TLS connection was closed without `close_notify`.
#[derive(Clone, Default)]
pub struct EndUnknown(pub Arc<AtomicBool>);

/// Normalize errors produced by the decompressors to `ErrorKind::InvalidData`
/// so that `http_loader` reports them as `NetworkError::DecompressionError`.
pub fn map_decode_error(err: io::Error) -> io::Error {
    if err.kind() == io::ErrorKind::InvalidData {
        return err;
    }

    let mut source: Option<&(dyn Error + 'static)> = err.get_ref().map(|e| e as _);
    while let Some(e) = source {
        if e.is::<BodyStreamError>() {
            return err;
        }

        source = match e.downcast_ref::<io::Error>() {
            Some(io_error) => io_error.get_ref().map(|e| e as _),
            None => e.source(),
        };
    }
    io::Error::new(io::ErrorKind::InvalidData, err)
}

/// A response decompressor over a non-blocking stream of bytes.
///
/// The inner decoder may be constructed asynchronously.
pub struct Decoder {
    inner: Inner,
}

type ZstdStream = FramedRead<ZstdReader<StreamReader<Peekable<BodyStream>, Bytes>>, BytesCodec>;

/// The bytes of a packed body as they arrive, see [`Decoder::keep_received`].
pub(crate) type ReceivedBytes = Arc<Mutex<Vec<u8>>>;

/// Unpacks a whole body of `length` bytes, with the decoders that unpack it as it arrives. All
/// that they read is in memory, so they never wait.
pub(crate) fn unpack(coding: ContentCoding, packed: &[u8], length: usize) -> io::Result<Vec<u8>> {
    fn read(reader: impl AsyncRead, length: usize) -> io::Result<Vec<u8>> {
        let mut body = Vec::with_capacity(length);
        let mut reader = pin!(reader);
        // One byte more than expected shows a body that is too long.
        let mut limited = (&mut reader).take(length as u64 + 1);
        let read = pin!(limited.read_to_end(&mut body));
        match read.poll(&mut Context::from_waker(Waker::noop())) {
            Poll::Ready(Ok(_)) if body.len() == length => Ok(body),
            Poll::Ready(Err(error)) => Err(error),
            _ => Err(io::ErrorKind::InvalidData.into()),
        }
    }
    match coding {
        ContentCoding::Brotli => read(BrotliDecoder::new(packed), length),
        ContentCoding::Deflate => read(ZlibDecoder::new(packed), length),
        ContentCoding::Gzip => read(GzipDecoder::new(packed), length),
        ContentCoding::Zstd => read(ZstdReader::new(packed), length),
    }
}

enum Inner {
    /// A `PlainText` decoder just returns the response content as is.
    PlainText(BodyStream),
    /// A `Gzip` decoder will uncompress the gzipped response content before returning it.
    Gzip(FramedRead<GzipDecoder<StreamReader<Peekable<BodyStream>, Bytes>>, BytesCodec>),
    /// A `Delfate` decoder will uncompress the inflated response content before returning it.
    Deflate(FramedRead<ZlibDecoder<StreamReader<Peekable<BodyStream>, Bytes>>, BytesCodec>),
    /// A `Brotli` decoder will uncompress the brotli-encoded response content before returning it.
    Brotli(FramedRead<BrotliDecoder<StreamReader<Peekable<BodyStream>, Bytes>>, BytesCodec>),
    /// A `Zstd` decoder will uncompress the zstd-encoded response content before returning it.
    Zstd(Box<ZstdStream>),
    /// A decoder that doesn't have a value yet.
    Pending(Pending),
}

/// A future attempt to poll the response body for EOF so we know whether to use gzip or not.
struct Pending {
    body: Peekable<BodyStream>,
    type_: ContentCoding,
}

impl fmt::Debug for Decoder {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.debug_struct("Decoder").finish()
    }
}

impl Decoder {
    /// A plain text decoder.
    ///
    /// This decoder will emit the underlying bytes as-is.
    #[inline]
    fn plain_text(
        body: BoxedBody,
        is_secure_scheme: bool,
        content_length: Option<ContentLength>,
        end_unknown: Option<EndUnknown>,
    ) -> Decoder {
        Decoder {
            inner: Inner::PlainText(BodyStream::new(
                body,
                is_secure_scheme,
                content_length,
                end_unknown,
            )),
        }
    }

    /// A pending decoder.
    ///
    /// This decoder will buffer and decompress bytes that are encoded in the expected format.
    #[inline]
    fn pending(
        body: BoxedBody,
        type_: ContentCoding,
        is_secure_scheme: bool,
        content_length: Option<ContentLength>,
        end_unknown: Option<EndUnknown>,
    ) -> Decoder {
        Decoder {
            inner: Inner::Pending(Pending {
                body: BodyStream::new(body, is_secure_scheme, content_length, end_unknown)
                    .peekable(),
                type_,
            }),
        }
    }

    /// Has the bytes of an encoded body collected as they arrive, and says how they are packed.
    /// To be called before the body is read.
    pub(crate) fn keep_received(&mut self) -> Option<(ContentCoding, ReceivedBytes)> {
        let Inner::Pending(ref mut pending) = self.inner else {
            return None;
        };
        let received = ReceivedBytes::default();
        pending.body.get_mut().received = Some(received.clone());
        Some((pending.type_, received))
    }

    /// Returns true if the content is encoded
    pub fn is_encoded(&self) -> bool {
        !matches!(self.inner, Inner::PlainText(_))
    }

    /// Constructs a Decoder from a hyper response.
    ///
    /// A decoder is just a wrapper around the hyper response that knows
    /// how to decode the content body of the response.
    ///
    /// Uses the correct variant by inspecting the Content-Encoding header.
    pub fn detect(response: Response<BoxedBody>, is_secure_scheme: bool) -> Response<Decoder> {
        let values = response
            .headers()
            .get_all(CONTENT_ENCODING)
            .iter()
            .chain(response.headers().get_all(TRANSFER_ENCODING).iter());
        let decoder = values.fold(None, |acc, enc| {
            acc.or_else(|| {
                if enc == HeaderValue::from_static("gzip") {
                    Some(ContentCoding::Gzip)
                } else if enc == HeaderValue::from_static("br") {
                    Some(ContentCoding::Brotli)
                } else if enc == HeaderValue::from_static("deflate") {
                    Some(ContentCoding::Deflate)
                } else if enc == HeaderValue::from_static("zstd") {
                    Some(ContentCoding::Zstd)
                } else {
                    None
                }
            })
        });
        let content_length = response.headers().typed_get::<ContentLength>();
        // Only the end of the connection ends such a body. HTTP/2 marks the end by itself.
        let ends_with_connection = response.version() <= Version::HTTP_11 &&
            !response.headers().contains_key(CONTENT_LENGTH) &&
            !response
                .headers()
                .get_all(TRANSFER_ENCODING)
                .iter()
                .next_back()
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.rsplit(',').next())
                .is_some_and(|coding| coding.trim().eq_ignore_ascii_case("chunked"));
        let end_unknown = ends_with_connection.then(EndUnknown::default);
        let body_end_unknown = end_unknown.clone();
        let mut response = match decoder {
            Some(type_) => response.map(|r| {
                Decoder::pending(r, type_, is_secure_scheme, content_length, body_end_unknown)
            }),
            None => response.map(|r| {
                Decoder::plain_text(r, is_secure_scheme, content_length, body_end_unknown)
            }),
        };
        if let Some(end_unknown) = end_unknown {
            response.extensions_mut().insert(end_unknown);
        }
        response
    }
}

impl Stream for Decoder {
    type Item = Result<Bytes, io::Error>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        // Do a read or poll for a pending decoder value.
        match self.inner {
            Inner::Pending(ref mut future) => match futures_core::ready!(Pin::new(future).poll(cx))
            {
                Ok(inner) => {
                    self.inner = inner;
                    self.poll_next(cx)
                },
                Err(e) => Poll::Ready(Some(Err(e))),
            },
            Inner::PlainText(ref mut body) => Pin::new(body).poll_next(cx),
            Inner::Gzip(ref mut decoder) => {
                match futures_core::ready!(Pin::new(decoder).poll_next(cx)) {
                    Some(Ok(bytes)) => Poll::Ready(Some(Ok(bytes.freeze()))),
                    Some(Err(err)) => Poll::Ready(Some(Err(map_decode_error(err)))),
                    None => Poll::Ready(None),
                }
            },
            Inner::Brotli(ref mut decoder) => {
                match futures_core::ready!(Pin::new(decoder).poll_next(cx)) {
                    Some(Ok(bytes)) => Poll::Ready(Some(Ok(bytes.freeze()))),
                    Some(Err(err)) => Poll::Ready(Some(Err(map_decode_error(err)))),
                    None => Poll::Ready(None),
                }
            },
            Inner::Deflate(ref mut decoder) => {
                match futures_core::ready!(Pin::new(decoder).poll_next(cx)) {
                    Some(Ok(bytes)) => Poll::Ready(Some(Ok(bytes.freeze()))),
                    Some(Err(err)) => Poll::Ready(Some(Err(map_decode_error(err)))),
                    None => Poll::Ready(None),
                }
            },
            Inner::Zstd(ref mut decoder) => {
                match futures_core::ready!(Pin::new(decoder).poll_next(cx)) {
                    Some(Ok(bytes)) => Poll::Ready(Some(Ok(bytes.freeze()))),
                    Some(Err(err)) => Poll::Ready(Some(Err(map_decode_error(err)))),
                    None => Poll::Ready(None),
                }
            },
        }
    }
}

impl Future for Pending {
    type Output = Result<Inner, io::Error>;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        match futures_core::ready!(Pin::new(&mut self.body).poll_peek(cx)) {
            Some(Ok(_)) => {
                // fallthrough
            },
            Some(Err(_e)) => {
                // error was just a ref, so we need to really poll to move it
                return Poll::Ready(Err(futures_core::ready!(
                    Pin::new(&mut self.body).poll_next(cx)
                )
                .expect("just peeked Some")
                .unwrap_err()));
            },
            None => return Poll::Ready(Ok(Inner::PlainText(BodyStream::empty()))),
        };

        let body = std::mem::replace(&mut self.body, BodyStream::empty().peekable());

        match self.type_ {
            ContentCoding::Brotli => Poll::Ready(Ok(Inner::Brotli(FramedRead::with_capacity(
                BrotliDecoder::new(StreamReader::new(body)),
                BytesCodec::new(),
                DECODER_BUFFER_SIZE,
            )))),
            ContentCoding::Gzip => Poll::Ready(Ok(Inner::Gzip(FramedRead::with_capacity(
                GzipDecoder::new(StreamReader::new(body)),
                BytesCodec::new(),
                DECODER_BUFFER_SIZE,
            )))),
            ContentCoding::Deflate => Poll::Ready(Ok(Inner::Deflate(FramedRead::with_capacity(
                ZlibDecoder::new(StreamReader::new(body)),
                BytesCodec::new(),
                DECODER_BUFFER_SIZE,
            )))),
            ContentCoding::Zstd => {
                Poll::Ready(Ok(Inner::Zstd(Box::new(FramedRead::with_capacity(
                    ZstdReader::new(StreamReader::new(body)),
                    BytesCodec::new(),
                    DECODER_BUFFER_SIZE,
                )))))
            },
        }
    }
}

struct BodyStream {
    body: BoxedBody,
    is_secure_scheme: bool,
    content_length: Option<ContentLength>,
    total_read: u64,
    /// `Some` if only the end of the connection ends this body.
    end_unknown: Option<EndUnknown>,
    /// Where the bytes are collected, see [`Decoder::keep_received`].
    received: Option<ReceivedBytes>,
}

impl BodyStream {
    fn empty() -> Self {
        BodyStream {
            body: http_body_util::Empty::new()
                .map_err(|_| unreachable!())
                .boxed(),
            is_secure_scheme: false,
            content_length: None,
            total_read: 0,
            end_unknown: None,
            received: None,
        }
    }

    fn new(
        body: BoxedBody,
        is_secure_scheme: bool,
        content_length: Option<ContentLength>,
        end_unknown: Option<EndUnknown>,
    ) -> Self {
        BodyStream {
            body,
            is_secure_scheme,
            content_length,
            total_read: 0,
            end_unknown,
            received: None,
        }
    }
}

impl Stream for BodyStream {
    type Item = Result<Bytes, io::Error>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context) -> Poll<Option<Self::Item>> {
        match futures_core::ready!(Pin::new(&mut self.body).poll_frame(cx)) {
            Some(Ok(bytes)) => {
                let Ok(bytes) = bytes.into_data() else {
                    return Poll::Ready(None);
                };
                self.total_read += bytes.len() as u64;
                if let Some(ref received) = self.received {
                    received.lock().extend_from_slice(&bytes);
                }
                Poll::Ready(Some(Ok(bytes)))
            },
            Some(Err(err)) => {
                // To prevent truncation attacks rustls treats close connection without a close_notify as
                // an error of type std::io::Error with ErrorKind::UnexpectedEof.
                // https://docs.rs/rustls/latest/rustls/manual/_03_howto/index.html#unexpected-eof
                //
                // The error can be safely ignored if we known that all content was received or is explicitly
                // set in preferences.
                //
                // A body that only the end of the connection ends is taken for whole too, as
                // other browsers do: many servers close that way. But it is marked.
                let all_content_read = self.content_length.is_some_and(|c| c.0 == self.total_read);
                let is_unexpected_eof = err
                    .source()
                    .and_then(|e| e.downcast_ref::<io::Error>())
                    .is_some_and(|e| e.kind() == io::ErrorKind::UnexpectedEof);
                if self.is_secure_scheme && is_unexpected_eof {
                    if all_content_read {
                        return Poll::Ready(None);
                    }
                    if let Some(ref end_unknown) = self.end_unknown {
                        end_unknown.0.store(true, Ordering::Release);
                        return Poll::Ready(None);
                    }
                }
                Poll::Ready(Some(Err(io::Error::other(BodyStreamError(err.into())))))
            },
            None => Poll::Ready(None),
        }
    }
}
