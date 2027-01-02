// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The sound of a content process, which has no device (`docs/design/media-rust.md`).
//!
//! Its mixer writes into a pipe ([`PipeDevice`]). The process that has the device reads the pipe
//! into its own mixer ([`Mixer::feed`]). The format is one and fixed: interleaved stereo, `f32`,
//! little-endian, [`RATE`] frames a second.
//!
//! **Nothing on the pipe is a message.** There is no header, no length and no format, and the
//! writer is not trusted: the reader reads into a buffer of one period, a sample that is not a
//! number is silence, and each is held within -1 and 1. A writer that is too fast waits, because
//! the pipe is read at the pace of the device.
//!
//! [`RATE`]: crate::sound::RATE

use std::io::{self, PipeReader, PipeWriter, Read, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

use crate::output::{Device, Mixer, PERIOD_SAMPLES};
use crate::player::Output;
use crate::sound::CHANNELS;

const SAMPLE_BYTES: usize = size_of::<f32>();
const FRAME_BYTES: usize = CHANNELS * SAMPLE_BYTES;
const PERIOD_BYTES: usize = PERIOD_SAMPLES * SAMPLE_BYTES;

/// The device of a content process's mixer: the pipe.
pub struct PipeDevice {
    pipe: Arc<PipeWriter>,
    bytes: Vec<u8>,
    /// Since when more than a period has waited in the pipe.
    #[cfg(target_os = "linux")]
    full_since: Option<std::time::Instant>,
}

/// A pipe that has been full for this long counts as not read. The first process may take this
/// long to open its device without a loss.
#[cfg(target_os = "linux")]
const UNREAD: std::time::Duration = std::time::Duration::from_millis(600);

impl PipeDevice {
    /// The mixer closes a device that has had no sound for a while; the pipe stays open.
    pub fn open(pipe: Arc<PipeWriter>) -> Result<Box<dyn Device>, String> {
        Ok(Box::new(PipeDevice {
            pipe,
            bytes: Vec::with_capacity(PERIOD_BYTES),
            #[cfg(target_os = "linux")]
            full_since: None,
        }))
    }
}

impl Device for PipeDevice {
    /// On Linux: until no more than a period waits in the pipe, which holds 64 KiB, so that the
    /// clock is not far ahead of what has been taken. Once the pipe has been full for [`UNREAD`],
    /// the answer is `false` at once until there is room again, and the clock goes at its own
    /// pace.
    #[cfg(target_os = "linux")]
    fn wait(&mut self) -> Result<bool, String> {
        use std::time::{Duration, Instant};

        loop {
            let waiting =
                rustix::io::ioctl_fionread(&self.pipe).map_err(|error| error.to_string())?;
            if waiting <= PERIOD_BYTES as u64 {
                self.full_since = None;
                return Ok(true);
            }
            if self.full_since.get_or_insert_with(Instant::now).elapsed() >= UNREAD {
                return Ok(false);
            }
            thread::sleep(Duration::from_millis(5));
        }
    }

    /// Elsewhere a write waits while the pipe is full, and that is the pace.
    #[cfg(not(target_os = "linux"))]
    fn wait(&mut self) -> Result<bool, String> {
        Ok(true)
    }

    fn play(&mut self, period: &[f32]) -> Result<(), String> {
        self.bytes.clear();
        self.bytes
            .extend(period.iter().flat_map(|sample| sample.to_le_bytes()));
        (&*self.pipe)
            .write_all(&self.bytes)
            .map_err(|error| error.to_string())
    }
}

/// The sound of one content process while it is played. Dropping it ends it at once, also while
/// the pipe still has a writer.
#[must_use]
pub struct Feeding {
    muted: Arc<AtomicBool>,
    ended: Arc<AtomicBool>,
    remove: Option<Box<dyn FnOnce() + Send>>,
}

impl Feeding {
    /// While muted, what arrives is taken as before and heard as silence.
    pub fn set_muted(&self, muted: bool) {
        self.muted.store(muted, Ordering::Relaxed);
    }
}

impl Drop for Feeding {
    fn drop(&mut self) {
        self.ended.store(true, Ordering::Relaxed);
        if let Some(remove) = self.remove.take() {
            remove();
        }
    }
}

impl Mixer {
    /// Mixes in what arrives through `pipe`, on a thread of its own, which ends when the pipe has
    /// no writer left. After [`Feeding`] is dropped nothing more is heard, and the thread ends
    /// with the next bytes. Until then it waits in its read: a writing end that was passed on
    /// costs a waiting thread and no sound.
    pub fn feed(self: &Arc<Self>, mut pipe: PipeReader) -> io::Result<Feeding> {
        let mut stream = self.stream();
        let muted = Arc::new(AtomicBool::new(false));
        let ended = Arc::new(AtomicBool::new(false));
        let feeding = Feeding {
            muted: muted.clone(),
            ended: ended.clone(),
            remove: Some(Box::new(stream.remover())),
        };
        thread::Builder::new()
            .name("MediaContent".to_owned())
            .spawn(move || {
                let mut bytes = vec![0; PERIOD_BYTES];
                let mut samples = Vec::with_capacity(PERIOD_SAMPLES);
                // The bytes of a frame that arrived in part, at the start of `bytes`.
                let mut kept = 0;
                loop {
                    let read = match pipe.read(&mut bytes[kept..]) {
                        Ok(0) => break,
                        Ok(read) => read,
                        Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                        Err(error) => {
                            log::warn!("The sound of a content process could not be read: {error}");
                            break;
                        },
                    };
                    if ended.load(Ordering::Relaxed) {
                        break;
                    }
                    let have = kept + read;
                    let whole = have - have % FRAME_BYTES;
                    let silent = muted.load(Ordering::Relaxed);
                    samples.clear();
                    samples.extend(bytes[..whole].as_chunks::<SAMPLE_BYTES>().0.iter().map(
                        |bytes| {
                            let value = f32::from_le_bytes(*bytes);
                            if silent || !value.is_finite() {
                                0.
                            } else {
                                value.clamp(-1., 1.)
                            }
                        },
                    ));
                    bytes.copy_within(whole..have, 0);
                    kept = have - whole;
                    if !samples.is_empty() {
                        stream.write(&samples);
                    }
                }
            })?;
        Ok(feeding)
    }
}

#[cfg(test)]
#[path = "content_tests.rs"]
mod tests;
