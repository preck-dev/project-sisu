// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The sound of a media process
//! (section 8.4 of `docs/design/process-broker/454-media-process.md`, "The sound").
//!
//! The media process has no socket and opens no device. It mixes its players ([`Mixer`]) into one
//! stream of one fixed format and writes it into a pipe. The first process takes it from the pipe
//! ([`Reader`]) and gives it to the device ([`play`]).
//!
//! **The pipe is not a gate:** nothing on it is a message. There is no header, no format, no
//! length. The reader reads into a buffer of a fixed size, never waits for the writer, and what has
//! not arrived is silence.
//!
//! **The end of the pipe is not the end of the media process.** A media process that has been
//! taken over can pass the writing end to another process. So the first process also stops
//! reading when it has ended the media process ([`Playing`]).
//!
//! **The clock of the media process** is what the pipe has taken: what was written into it less
//! what is still in it ([`Stream::delay`]). What the device holds is not in that count.

use std::collections::{HashMap, VecDeque};
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

/// Samples of each channel in a second.
pub const RATE: u32 = 48_000;
pub const CHANNELS: usize = 2;
/// The bytes of one frame: one `f32`, little-endian, for each channel.
pub const FRAME_BYTES: usize = CHANNELS * size_of::<f32>();
/// The frames that are taken at once: 20 ms.
pub const PERIOD_FRAMES: usize = 960;
/// The time that a period lasts.
pub const PERIOD: Duration = Duration::from_millis(20);
const PERIOD_SAMPLES: usize = PERIOD_FRAMES * CHANNELS;
const PERIOD_BYTES: usize = PERIOD_FRAMES * FRAME_BYTES;
/// The samples of one player that wait for the mixer before its thread waits.
const QUEUE: usize = 2 * PERIOD_SAMPLES;
/// The periods without a byte after which the device is closed: 2 s.
const QUIET_PERIODS: u32 = 100;
/// How often a device is looked for while there is none.
const RETRY: Duration = Duration::from_secs(1);
/// How long a thread that sleeps for bytes takes at most to see that it is to stop.
const STOP_LOOK: Duration = Duration::from_secs(1);

/// The samples of one period, interleaved.
pub type Period = [f32; PERIOD_SAMPLES];

/// A new pipe for the sound of one media process: the end that is read and the end that is written.
/// Both are closed on `exec`. Reading never waits.
pub fn pipe() -> io::Result<(OwnedFd, OwnedFd)> {
    let mut ends = [0; 2];
    // SAFETY: `pipe2` writes two numbers into the array.
    #[expect(unsafe_code)]
    if unsafe { libc::pipe2(ends.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: both descriptors are new and have no other owner.
    #[expect(unsafe_code)]
    let (read, write) = unsafe { (OwnedFd::from_raw_fd(ends[0]), OwnedFd::from_raw_fd(ends[1])) };
    // A process whose standard streams were closed gets one of their numbers for a new pipe. The
    // child's own streams are put there when it is started, so the pipe is moved above them.
    let (read, write) = (above_the_streams(read)?, above_the_streams(write)?);
    // Only the reading end: the writer is to wait while the pipe is full.
    // SAFETY: `fcntl` takes numbers only.
    #[expect(unsafe_code)]
    if unsafe { libc::fcntl(read.as_raw_fd(), libc::F_SETFL, libc::O_NONBLOCK) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok((read, write))
}

/// `end`, or a copy of it with a number above those of the three standard streams.
fn above_the_streams(end: OwnedFd) -> io::Result<OwnedFd> {
    if end.as_raw_fd() > libc::STDERR_FILENO {
        return Ok(end);
    }
    // SAFETY: `fcntl` takes numbers only.
    #[expect(unsafe_code)]
    let copy = unsafe {
        libc::fcntl(
            end.as_raw_fd(),
            libc::F_DUPFD_CLOEXEC,
            libc::STDERR_FILENO + 1,
        )
    };
    if copy < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the descriptor is new and has no other owner.
    #[expect(unsafe_code)]
    Ok(unsafe { OwnedFd::from_raw_fd(copy) })
}

/// The first process's end of the pipe.
pub struct Reader {
    pipe: File,
    bytes: Box<[u8; PERIOD_BYTES]>,
    /// The bytes of a frame that arrived in part, at the start of `bytes`.
    kept: usize,
    muted: Arc<AtomicBool>,
    /// Set when the [`Playing`] of this reader is dropped.
    stopped: Arc<AtomicBool>,
}

impl Reader {
    /// `read_end` is the one that [`pipe`] returned: it does not block.
    pub fn new(read_end: OwnedFd) -> Reader {
        Reader {
            pipe: File::from(read_end),
            bytes: Box::new([0; PERIOD_BYTES]),
            kept: 0,
            muted: Default::default(),
            stopped: Default::default(),
        }
    }

    /// While this is true, what is read is discarded and the device gets silence. It is applied
    /// here and not by the media process, which may have been taken over.
    pub fn muted(&self) -> Arc<AtomicBool> {
        self.muted.clone()
    }

    /// [`muted`](Reader::muted) with a flag that the caller has already.
    pub fn muted_by(mut self, muted: Arc<AtomicBool>) -> Reader {
        self.muted = muted;
        self
    }

    /// Takes what has arrived, at most one period, without waiting. The rest of the period is
    /// silence. Returns the frames that were taken, or `None` once the writer is gone and the pipe
    /// is empty.
    pub fn read(&mut self, period: &mut Period) -> Option<usize> {
        period.fill(0.0);
        let read = match self.pipe.read(&mut self.bytes[self.kept..]) {
            Ok(0) => return None,
            Ok(read) => read,
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                ) =>
            {
                0
            },
            Err(error) => {
                log::warn!("preck-media: the sound could not be read: {error}");
                return None;
            },
        };
        let have = self.kept + read;
        let whole = have - have % FRAME_BYTES;
        if !self.muted.load(Ordering::Relaxed) {
            for (sample, bytes) in period
                .iter_mut()
                .zip(self.bytes[..whole].as_chunks::<{ size_of::<f32>() }>().0)
            {
                let value = f32::from_le_bytes(*bytes);
                *sample = if value.is_finite() {
                    value.clamp(-1.0, 1.0)
                } else {
                    0.0
                };
            }
        }
        self.bytes.copy_within(whole..have, 0);
        self.kept = have - whole;
        Some(whole / FRAME_BYTES)
    }

    fn is_stopped(&self) -> bool {
        self.stopped.load(Ordering::Relaxed)
    }

    /// Sleeps until there is something to read, the writer is gone or the reader is to stop.
    fn wait_for_bytes(&self) {
        let mut waited = libc::pollfd {
            fd: self.pipe.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        while !self.is_stopped() {
            // SAFETY: `poll` writes only into the one entry, which lives through the call.
            #[expect(unsafe_code)]
            let ready = unsafe { libc::poll(&mut waited, 1, STOP_LOOK.as_millis() as libc::c_int) };
            if ready > 0 ||
                (ready < 0 && io::Error::last_os_error().kind() != io::ErrorKind::Interrupted)
            {
                return;
            }
        }
    }
}

/// A sound device of the first process.
pub trait Device {
    /// Waits until the device asks for the next period. An error: the device is gone.
    fn wait(&mut self) -> Result<(), String>;
    /// Gives it the period that it asked for.
    fn play(&mut self, period: &Period) -> Result<(), String>;
}

/// The sound of one media process while it is played. Dropping this stops it, also while the
/// pipe still has a writer: the thread of [`start`] then closes the device and its end.
#[must_use]
pub struct Playing(Arc<AtomicBool>);

impl Drop for Playing {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// [`play`] on a thread of its own, made by `thread`. An error: there is no thread, and nothing
/// reads the pipe.
pub fn start(
    thread: thread::Builder,
    reader: Reader,
    open: impl FnMut() -> Result<Box<dyn Device>, String> + Send + 'static,
) -> io::Result<Playing> {
    let playing = Playing(reader.stopped.clone());
    thread
        .name("MediaSound".to_owned())
        .spawn(move || play(reader, open))?;
    Ok(playing)
}

/// Gives the device what `reader` takes from the pipe, until the writer is gone or the
/// [`Playing`] of the reader is dropped. Without a device
/// (`open` fails, or the device fails) the sound is taken at its own pace and discarded, so that
/// the media process's clock goes on; a device is looked for again every second. While nothing
/// comes for 2 s, the device is closed and the thread sleeps until something does.
pub fn play(mut reader: Reader, mut open: impl FnMut() -> Result<Box<dyn Device>, String>) {
    let mut period: Box<Period> = Box::new([0.0; PERIOD_SAMPLES]);
    let mut told = false;
    loop {
        reader.wait_for_bytes();
        let mut device: Option<Box<dyn Device>> = None;
        let mut looked: Option<Instant> = None;
        let mut quiet = 0;
        // When the next period is due while there is no device.
        let mut due = Instant::now();
        while quiet < QUIET_PERIODS {
            if reader.is_stopped() {
                return;
            }
            if device.is_none() && looked.is_none_or(|looked| looked.elapsed() >= RETRY) {
                match open() {
                    Ok(opened) => {
                        device = Some(opened);
                        told = false;
                    },
                    Err(error) => {
                        if !told {
                            log::warn!("preck-media: no sound device: {error}");
                            told = true;
                        }
                    },
                }
                looked = Some(Instant::now());
            }
            let asked = match &mut device {
                Some(device) => device.wait(),
                None => Ok(()),
            };
            if let Err(error) = asked {
                log::warn!("preck-media: the sound device is gone: {error}");
                device = None;
                due = Instant::now();
            }
            if device.is_none() {
                thread::sleep(due.saturating_duration_since(Instant::now()));
                // What is missed by more than a few periods is not caught up with.
                due = due.max(Instant::now() - 5 * PERIOD) + PERIOD;
            }
            let Some(frames) = reader.read(&mut period) else {
                return;
            };
            quiet = if frames == 0 { quiet + 1 } else { 0 };
            let played = match &mut device {
                Some(device) => device.play(&period),
                None => Ok(()),
            };
            if let Err(error) = played {
                log::warn!("preck-media: the sound device is gone: {error}");
                device = None;
                due = Instant::now();
            }
        }
    }
}

/// The samples of one player that the mixer has not taken.
#[derive(Default)]
struct Queue {
    samples: VecDeque<f32>,
    /// How often the queue was emptied: a write that waits then drops what it holds.
    flushes: u64,
}

#[derive(Default)]
struct Mixing {
    queues: HashMap<u64, Queue>,
    last: u64,
    /// The bytes that the mixer has taken from the queues and not yet written.
    in_hand: usize,
    /// The first process is gone.
    closed: bool,
}

/// The media process's end of the pipe: it adds up the players and writes the one stream.
pub struct Mixer {
    mixing: Mutex<Mixing>,
    changed: Condvar,
    pipe: File,
}

impl Mixer {
    /// Starts the thread that writes into `write_end`.
    pub fn start(write_end: OwnedFd) -> io::Result<Arc<Mixer>> {
        let mixer = Arc::new(Mixer {
            mixing: Default::default(),
            changed: Condvar::new(),
            pipe: File::from(write_end),
        });
        let running = mixer.clone();
        thread::Builder::new()
            .name("MediaMixer".to_owned())
            .spawn(move || running.run())?;
        Ok(mixer)
    }

    fn mixing(&self) -> MutexGuard<'_, Mixing> {
        self.mixing.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn wait<'a>(&self, mixing: MutexGuard<'a, Mixing>) -> MutexGuard<'a, Mixing> {
        self.changed
            .wait(mixing)
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// The stream of one player.
    pub fn stream(self: &Arc<Self>) -> Stream {
        let mut mixing = self.mixing();
        mixing.last += 1;
        let number = mixing.last;
        mixing.queues.insert(number, Queue::default());
        Stream {
            mixer: self.clone(),
            number,
        }
    }

    fn run(&self) {
        let mut bytes = Vec::with_capacity(PERIOD_BYTES);
        loop {
            let mut mixing = self.mixing();
            // As many samples as each player that has any can give, so that nothing is filled up
            // with silence in the middle of a stream. A player with none is left out.
            let count = loop {
                let shortest = mixing
                    .queues
                    .values()
                    .map(|queue| queue.samples.len())
                    .filter(|length| *length >= CHANNELS)
                    .min();
                match shortest {
                    Some(length) => break length.min(PERIOD_SAMPLES) / CHANNELS * CHANNELS,
                    None => mixing = self.wait(mixing),
                }
            };
            let mut sum = vec![0.0f32; count];
            for queue in mixing.queues.values_mut() {
                if queue.samples.len() >= CHANNELS {
                    for (sum, sample) in sum.iter_mut().zip(queue.samples.drain(..count)) {
                        *sum += sample;
                    }
                }
            }
            bytes.clear();
            bytes.extend(sum.iter().flat_map(|sample| sample.to_le_bytes()));
            mixing.in_hand = bytes.len();
            drop(mixing);
            self.changed.notify_all();

            let mut rest = &bytes[..];
            while !rest.is_empty() {
                match (&self.pipe).write(rest) {
                    Ok(written) => {
                        rest = &rest[written..];
                        self.mixing().in_hand = rest.len();
                    },
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => {},
                    Err(error) => {
                        log::warn!("preck-media: the sound could not be written: {error}");
                        self.mixing().closed = true;
                        self.changed.notify_all();
                        return;
                    },
                }
            }
        }
    }

    /// The bytes that are in the pipe.
    fn in_pipe(&self) -> usize {
        let mut bytes: libc::c_int = 0;
        // SAFETY: `FIONREAD` writes one `int`. Linux answers it on either end of a pipe.
        #[expect(unsafe_code)]
        let result = unsafe { libc::ioctl(self.pipe.as_raw_fd(), libc::FIONREAD, &raw mut bytes) };
        if result == 0 {
            usize::try_from(bytes).unwrap_or(0)
        } else {
            0
        }
    }
}

/// The sound of one player. Dropping it takes what waits out of the mix.
pub struct Stream {
    mixer: Arc<Mixer>,
    number: u64,
}

impl Stream {
    /// Adds interleaved `f32` little-endian samples, whole frames of them, and waits while enough
    /// wait already: the player then goes at the pace of the pipe, which is the device's.
    pub fn write(&self, data: &[u8]) {
        let mut mixing = self.mixer.mixing();
        let flushes = mixing
            .queues
            .get(&self.number)
            .map_or(0, |queue| queue.flushes);
        loop {
            if mixing.closed {
                return;
            }
            let Some(queue) = mixing.queues.get_mut(&self.number) else {
                return;
            };
            if queue.flushes != flushes {
                return;
            }
            if queue.samples.len() < QUEUE {
                queue.samples.extend(
                    data.as_chunks::<{ size_of::<f32>() }>()
                        .0
                        .iter()
                        .map(|bytes| f32::from_le_bytes(*bytes)),
                );
                break;
            }
            mixing = self.mixer.wait(mixing);
        }
        drop(mixing);
        self.mixer.changed.notify_all();
    }

    /// The frames that were written and that the first process has not taken yet.
    pub fn delay(&self) -> u32 {
        let mixing = self.mixer.mixing();
        let queued = mixing
            .queues
            .get(&self.number)
            .map_or(0, |queue| queue.samples.len() / CHANNELS);
        let on_the_way = (mixing.in_hand + self.mixer.in_pipe()) / FRAME_BYTES;
        u32::try_from(queued + on_the_way).unwrap_or(u32::MAX)
    }

    /// Forgets what waits, and ends a [`write`](Stream::write) that waits.
    pub fn flush(&self) {
        if let Some(queue) = self.mixer.mixing().queues.get_mut(&self.number) {
            queue.samples.clear();
            queue.flushes += 1;
        }
        self.mixer.changed.notify_all();
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.mixer.mixing().queues.remove(&self.number);
        self.mixer.changed.notify_all();
    }
}
