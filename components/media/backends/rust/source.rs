// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The bytes of a resource, as a window that moves over it.
//!
//! The element pushes bytes in on the script thread, which never waits here. A reader on a thread
//! of its own takes them out, and waits for those that have not come. A place that the window has
//! left, or that is far ahead of it, is asked for through the [`Fetcher`].

use std::collections::VecDeque;
use std::io;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

use servo_media_player::PlayerError;
use symphonia::core::io::MediaSource;

/// Compressed bytes that one player holds.
pub const HELD_LIMIT: usize = 32 * 1024 * 1024;
/// How far ahead of the window a reader waits for the bytes to come, and does not ask for them.
const WAIT_AHEAD: u64 = 4 * 1024 * 1024;
/// Bytes that stay behind the reader when room is made.
const KEPT_BEHIND: usize = 64 * 1024;

/// Asks whoever pushes the bytes to go on from another place.
pub trait Fetcher: Send + Sync {
    /// Returns when the next [`ByteQueue::push`] brings the bytes from `offset` on, after it has
    /// called [`ByteQueue::restart_at`]; `false` if that cannot be had.
    fn fetch(&self, queue: &ByteQueue, offset: u64) -> bool;
}

#[derive(Default)]
struct Window {
    data: VecDeque<u8>,
    /// The place in the resource of the first byte of `data`.
    base: u64,
    /// The place of the reader.
    read_at: u64,
    size: Option<u64>,
    /// The resource can be asked for from any place.
    has_ranges: bool,
    ended: bool,
    /// A push was refused: whoever pushes has stopped.
    stopped: bool,
    closed: bool,
    interrupted: bool,
}

impl Window {
    fn end(&self) -> u64 {
        self.base + self.data.len() as u64
    }
}

pub struct ByteQueue {
    window: Mutex<Window>,
    changed: Condvar,
    limit: usize,
}

impl ByteQueue {
    pub fn new(limit: usize) -> Self {
        Self {
            window: Mutex::default(),
            changed: Condvar::new(),
            limit,
        }
    }

    fn lock(&self) -> MutexGuard<'_, Window> {
        self.window.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn set_size(&self, size: u64) {
        self.lock().size = (size > 0).then_some(size);
    }

    pub fn set_has_ranges(&self, has_ranges: bool) {
        self.lock().has_ranges = has_ranges;
    }

    pub fn push(&self, data: &[u8]) -> Result<(), PlayerError> {
        let mut window = self.lock();
        let over = (window.data.len() + data.len()).saturating_sub(self.limit);
        if over > 0 {
            let behind = window.read_at.saturating_sub(window.base) as usize;
            // A reader that waits for these very bytes does not keep the others out.
            let kept = if window.read_at >= window.end() {
                0
            } else {
                KEPT_BEHIND.min(self.limit / 4)
            };
            let dropped = over.min(behind.saturating_sub(kept)).min(window.data.len());
            window.data.drain(..dropped);
            window.base += dropped as u64;
        }
        // A piece that is larger than the limit is taken by an empty window: else it never would.
        if !window.data.is_empty() && window.data.len() + data.len() > self.limit {
            window.stopped = true;
            return Err(PlayerError::EnoughData);
        }
        window.data.extend(data);
        window.stopped = false;
        self.changed.notify_all();
        Ok(())
    }

    pub fn has_room(&self) -> bool {
        let window = self.lock();
        window.end().saturating_sub(window.read_at) < self.limit as u64
    }

    pub fn end_of_stream(&self) {
        self.lock().ended = true;
        self.changed.notify_all();
    }

    /// What is pushed from now on begins at `offset`.
    pub fn restart_at(&self, offset: u64) {
        let mut window = self.lock();
        if offset != window.end() {
            window.data.clear();
            window.base = offset;
        }
        window.ended = false;
        window.stopped = false;
    }

    /// Makes a reader that waits, or would wait, return an error, until it is taken back.
    pub fn interrupt(&self, interrupted: bool) {
        self.lock().interrupted = interrupted;
        self.changed.notify_all();
    }

    pub fn close(&self) {
        let mut window = self.lock();
        window.closed = true;
        window.data = VecDeque::new();
        self.changed.notify_all();
    }

    pub fn held(&self) -> usize {
        self.lock().data.len()
    }

    /// The part of the resource that is held, from 0 to 1. `None` while its length is unknown.
    pub fn held_part(&self) -> Option<(f64, f64)> {
        let window = self.lock();
        if window.ended && window.base == 0 {
            return Some((0., 1.));
        }
        let size = window.size? as f64;
        Some((
            (window.base as f64 / size).min(1.),
            (window.end() as f64 / size).min(1.),
        ))
    }

    /// Whether any place of the resource can be read.
    pub fn can_seek(&self) -> bool {
        let window = self.lock();
        window.has_ranges || (window.ended && window.base == 0)
    }

    fn size(&self) -> Option<u64> {
        let window = self.lock();
        window
            .size
            .or((window.ended && window.base == 0).then(|| window.end()))
    }

    /// Reads at `offset`, and waits for the bytes. 0 is the end of the resource.
    fn read_at(&self, offset: u64, buffer: &mut [u8], fetcher: &dyn Fetcher) -> io::Result<usize> {
        let mut window = self.lock();
        window.read_at = offset;
        loop {
            if window.closed {
                return Err(io::Error::other("the player is closed"));
            }
            if window.interrupted {
                return Err(io::Error::other("the reader is interrupted"));
            }
            if window.size.is_some_and(|size| offset >= size) {
                return Ok(0);
            }
            let (base, end) = (window.base, window.end());
            // Whoever pushes has stopped: go on before the window runs dry.
            let runs_dry = window.stopped &&
                offset >= base &&
                end.saturating_sub(offset) < (self.limit / 4) as u64;
            let ask = if offset < base || (!window.ended && offset > end + WAIT_AHEAD) {
                // Without ranges the fetch begins at the start again and drops what is before.
                Some(offset)
            } else if runs_dry {
                window.stopped = false;
                Some(end)
            } else {
                None
            };
            if let Some(from) = ask {
                drop(window);
                if !fetcher.fetch(self, from) {
                    return Err(io::Error::other("the bytes cannot be fetched again"));
                }
                window = self.lock();
                continue;
            }
            if offset < end {
                let start = (offset - base) as usize;
                let (first, second) = window.data.as_slices();
                let slice = if start < first.len() {
                    &first[start..]
                } else {
                    &second[start - first.len()..]
                };
                let count = slice.len().min(buffer.len());
                buffer[..count].copy_from_slice(&slice[..count]);
                window.read_at = offset + count as u64;
                return Ok(count);
            }
            if window.ended {
                return Ok(0);
            }
            window = self
                .changed
                .wait(window)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }
}

/// The reader's side of a [`ByteQueue`].
pub struct ByteSource {
    queue: Arc<ByteQueue>,
    fetcher: Arc<dyn Fetcher>,
    /// Where the resource begins for the reader: what is before it is not given to it.
    start: u64,
    position: u64,
}

impl ByteSource {
    pub fn new(queue: Arc<ByteQueue>, fetcher: Arc<dyn Fetcher>) -> Self {
        Self {
            queue,
            fetcher,
            start: 0,
            position: 0,
        }
    }

    /// Skips the ID3v2 tags at the start, by the length that each one says. Symphonia would
    /// search them byte by byte, or read them whole.
    pub fn skip_id3v2(mut self) -> io::Result<Self> {
        loop {
            let mut header = [0; 10];
            let mut read = 0;
            while read < header.len() {
                let count = io::Read::read(&mut self, &mut header[read..])?;
                if count == 0 {
                    break;
                }
                read += count;
            }
            match id3v2_length(&header[..read]) {
                Some(length) => {
                    self.start += length;
                    self.position = 0;
                },
                None => {
                    self.position = 0;
                    return Ok(self);
                },
            }
        }
    }
}

/// The length of the ID3v2 tag that `header` begins, header and footer included.
fn id3v2_length(header: &[u8]) -> Option<u64> {
    let header: &[u8; 10] = header.try_into().ok()?;
    if &header[..3] != b"ID3" || header[3] == 0xff || header[6..].iter().any(|byte| *byte > 0x7f) {
        return None;
    }
    let body = header[6..]
        .iter()
        .fold(0u64, |length, byte| (length << 7) | u64::from(*byte));
    let footer = if header[5] & 0x10 != 0 { 10 } else { 0 };
    Some(10 + body + footer)
}

impl io::Read for ByteSource {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if buffer.is_empty() {
            return Ok(0);
        }
        let count = self
            .queue
            .read_at(self.start + self.position, buffer, &*self.fetcher)?;
        self.position += count as u64;
        Ok(count)
    }
}

impl io::Seek for ByteSource {
    fn seek(&mut self, to: io::SeekFrom) -> io::Result<u64> {
        let position = match to {
            io::SeekFrom::Start(position) => Some(position),
            io::SeekFrom::Current(by) => self.position.checked_add_signed(by),
            io::SeekFrom::End(by) => self
                .byte_len()
                .and_then(|length| length.checked_add_signed(by)),
        };
        self.position = position.ok_or(io::ErrorKind::InvalidInput)?;
        Ok(self.position)
    }
}

impl MediaSource for ByteSource {
    fn is_seekable(&self) -> bool {
        self.queue.can_seek()
    }

    fn byte_len(&self) -> Option<u64> {
        self.queue
            .size()
            .map(|size| size.saturating_sub(self.start))
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Seek};

    use super::*;

    /// Serves a resource as a media element does, until a push is refused or the resource ends,
    /// and notes what was asked for.
    struct Server {
        resource: Vec<u8>,
        asked: Mutex<Vec<u64>>,
    }

    impl Fetcher for Server {
        fn fetch(&self, queue: &ByteQueue, offset: u64) -> bool {
            self.asked.lock().unwrap().push(offset);
            queue.restart_at(offset);
            for piece in self.resource[offset as usize..].chunks(4 * 1024) {
                if queue.push(piece).is_err() {
                    return true;
                }
            }
            queue.end_of_stream();
            true
        }
    }

    fn server(length: usize) -> Arc<Server> {
        Arc::new(Server {
            resource: (0..length).map(|at| (at % 251) as u8).collect(),
            asked: Mutex::default(),
        })
    }

    #[test]
    fn a_full_window_refuses_and_is_filled_on_before_it_runs_dry() {
        let server = server(512 * 1024);
        let queue = Arc::new(ByteQueue::new(200 * 1024));
        queue.set_size(512 * 1024);
        queue.push(&server.resource[..200 * 1024]).unwrap();
        assert_eq!(
            queue.push(&server.resource[200 * 1024..201 * 1024]),
            Err(PlayerError::EnoughData)
        );
        assert!(!queue.has_room());
        let mut source = ByteSource::new(queue.clone(), server.clone());
        let mut all = Vec::new();
        source.read_to_end(&mut all).unwrap();
        assert_eq!(all, server.resource);
        // Each fetch goes on where the window ended.
        assert_eq!(server.asked.lock().unwrap()[0], 200 * 1024);
        assert!(queue.held() <= 200 * 1024);

        // A place that the window has left is asked for.
        source.seek(io::SeekFrom::Start(5)).unwrap();
        let mut byte = [0];
        source.read_exact(&mut byte).unwrap();
        assert_eq!(byte[0], 5);
        assert_eq!(server.asked.lock().unwrap().last(), Some(&5));
    }

    #[test]
    fn a_broken_off_resource_ends_where_it_broke() {
        let queue = Arc::new(ByteQueue::new(HELD_LIMIT));
        queue.set_size(100);
        queue.push(&[1, 2, 3]).unwrap();
        queue.end_of_stream();
        let mut all = Vec::new();
        ByteSource::new(queue, server(0))
            .read_to_end(&mut all)
            .unwrap();
        assert_eq!(all, [1, 2, 3]);
    }

    #[test]
    fn id3v2_tags_are_skipped_by_their_length() {
        let mut file = b"ID3\x04\0\0\0\0\x01\x00".to_vec();
        file.extend([0xff; 128]);
        file.extend(b"ID3\x04\0\0\0\0\0\x02xxsound");
        let queue = Arc::new(ByteQueue::new(HELD_LIMIT));
        queue.push(&file).unwrap();
        queue.end_of_stream();
        let mut source = ByteSource::new(queue, server(0)).skip_id3v2().unwrap();
        assert_eq!(source.byte_len(), Some(5));
        let mut all = Vec::new();
        source.read_to_end(&mut all).unwrap();
        assert_eq!(all, b"sound");
    }

    #[test]
    fn a_tag_with_a_false_length_ends_in_nothing() {
        let queue = Arc::new(ByteQueue::new(HELD_LIMIT));
        queue.push(b"ID3\x04\0\0\x7f\x7f\x7f\x7fsound").unwrap();
        queue.end_of_stream();
        let mut source = ByteSource::new(queue, server(0)).skip_id3v2().unwrap();
        assert_eq!(source.read(&mut [0; 8]).unwrap(), 0);
    }
}
