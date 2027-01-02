// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The system's default output device, through `cpal`: WASAPI on Windows, ALSA on Linux.
//!
//! `cpal` asks for samples on a thread of its own. The mixer puts them into a [`Buffer`] and waits
//! while enough are there. While a device does not ask (one that has just been opened, or whose
//! sound server stands still) the mixer goes on at its own pace, and what does not fit is dropped.
//! One that has not asked for [`STALLED`], as one that was unplugged may do without a word, is
//! given up.

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use crate::output::{Device, PERIOD_SAMPLES};
use crate::sound::{CHANNELS, RATE};

/// How much longer than its own period a device may be late before the mixer stops waiting.
const LATE: Duration = Duration::from_millis(200);
/// A device that has taken nothing for this long is gone.
const STALLED: Duration = Duration::from_secs(5);

struct Waiting {
    samples: VecDeque<f32>,
    /// The most samples that the device has asked for at once.
    asked: usize,
    /// When the device last asked, or when it was opened.
    took: Instant,
    /// Why the device cannot be used any more.
    gone: Option<String>,
}

impl Default for Waiting {
    fn default() -> Waiting {
        Waiting {
            samples: VecDeque::new(),
            asked: 0,
            took: Instant::now(),
            gone: None,
        }
    }
}

/// What lies between the mixer and the device's thread.
#[derive(Default)]
pub(crate) struct Buffer {
    waiting: Mutex<Waiting>,
    changed: Condvar,
}

impl Buffer {
    fn lock(&self) -> MutexGuard<'_, Waiting> {
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Waits until there is less than what the device takes at once, and one period on top:
    /// `true`. `false`: there is no room and the device is `late` with asking. An error: it has
    /// not asked for `stalled`.
    fn wait_for_room(&self, late: Duration, stalled: Duration) -> Result<bool, String> {
        let mut waiting = self.lock();
        loop {
            if let Some(why) = &waiting.gone {
                return Err(why.clone());
            }
            if waiting.samples.len() < waiting.asked + PERIOD_SAMPLES {
                return Ok(true);
            }
            let silent = waiting.took.elapsed();
            if silent >= stalled {
                return Err("the device takes nothing".to_owned());
            }
            let period =
                Duration::from_secs_f64(waiting.asked as f64 / (f64::from(RATE) * CHANNELS as f64));
            let late = late + period;
            if silent >= late {
                return Ok(false);
            }
            waiting = self
                .changed
                .wait_timeout(waiting, late.min(stalled) - silent)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    fn put(&self, samples: &[f32]) {
        self.lock().samples.extend(samples);
    }

    /// Fills what the device asks for, with silence where there is nothing.
    pub(crate) fn give(&self, out: &mut [f32]) {
        let mut waiting = self.lock();
        waiting.took = Instant::now();
        waiting.asked = waiting.asked.max(out.len());
        let count = waiting.samples.len().min(out.len());
        for (to, from) in out.iter_mut().zip(waiting.samples.drain(..count)) {
            *to = from;
        }
        out[count..].fill(0.);
        drop(waiting);
        self.changed.notify_all();
    }

    fn fail(&self, why: String) {
        self.lock().gone = Some(why);
        self.changed.notify_all();
    }
}

/// A device that takes from a [`Buffer`] for as long as `stream` lives.
pub(crate) struct Buffered<S> {
    buffer: Arc<Buffer>,
    _stream: S,
}

impl<S> Buffered<S> {
    /// `stream` has begun to play. How long the device has not asked counts from here: opening it
    /// may have taken longer than [`STALLED`].
    pub(crate) fn started(buffer: Arc<Buffer>, stream: S) -> Self {
        buffer.lock().took = Instant::now();
        Buffered {
            buffer,
            _stream: stream,
        }
    }
}

impl<S: Send> Device for Buffered<S> {
    fn wait(&mut self) -> Result<bool, String> {
        self.buffer.wait_for_room(LATE, STALLED)
    }

    fn play(&mut self, period: &[f32]) -> Result<(), String> {
        self.buffer.put(period);
        Ok(())
    }
}

/// Opens the default output device.
#[cfg(any(windows, all(target_os = "linux", not(target_env = "ohos"))))]
pub fn open() -> Result<Box<dyn Device>, String> {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

    let device = cpal::default_host()
        .default_output_device()
        .ok_or("there is no output device")?;
    let build = |buffer_size| {
        let buffer = Arc::new(Buffer::default());
        let (to_give, to_fail) = (buffer.clone(), buffer.clone());
        let stream = device.build_output_stream(
            cpal::StreamConfig {
                channels: CHANNELS as u16,
                sample_rate: RATE,
                buffer_size,
            },
            move |out: &mut [f32], _| to_give.give(out),
            move |error| {
                // The others (an underrun, another default device) leave the stream playing.
                if matches!(
                    error.kind(),
                    cpal::ErrorKind::DeviceNotAvailable | cpal::ErrorKind::StreamInvalidated
                ) {
                    to_fail.fail(error.to_string());
                }
            },
            None,
        )?;
        stream.play()?;
        Ok::<_, cpal::Error>(Buffered::started(buffer, stream))
    };
    // Periods of 20 ms where the device can, else what it likes.
    let opened = build(cpal::BufferSize::Fixed(crate::output::PERIOD_FRAMES as u32))
        .or_else(|_| build(cpal::BufferSize::Default))
        .map_err(|error| error.to_string())?;
    Ok(Box::new(opened))
}

/// This system has no output.
#[cfg(not(any(windows, all(target_os = "linux", not(target_env = "ohos")))))]
pub fn open() -> Result<Box<dyn Device>, String> {
    Err("no sound output on this system".to_owned())
}

#[cfg(test)]
mod tests {
    use std::thread;

    use super::*;

    #[test]
    fn a_device_that_takes_nothing_is_given_up() {
        // From before the buffer's own clock: a busy machine can only make the times longer.
        let started = Instant::now();
        let buffer = Buffer::default();
        let (late, stalled) = (Duration::from_millis(50), Duration::from_millis(100));
        assert_eq!(buffer.wait_for_room(late, stalled), Ok(true));
        buffer.put(&[0.5; PERIOD_SAMPLES]);
        // Late, but far from given up, however long the test's thread was held.
        let far = Duration::from_secs(60);
        assert_eq!(buffer.wait_for_room(late, far), Ok(false));
        assert!(started.elapsed() >= Duration::from_millis(40));
        thread::sleep(stalled);
        assert!(buffer.wait_for_room(late, stalled).is_err());
        let mut out = [1.; 4];
        buffer.give(&mut out);
        assert_eq!(out, [0.5; 4]);
    }

    #[test]
    fn a_device_that_was_slow_to_open_is_not_given_up_for_that() {
        let buffer = Arc::new(Buffer::default());
        // A second, so that a busy machine does not use it up between the two calls below.
        let stalled = Duration::from_secs(1);
        buffer.put(&[0.5; PERIOD_SAMPLES]);
        thread::sleep(stalled);
        let device = Buffered::started(buffer, ());
        assert_eq!(
            device
                .buffer
                .wait_for_room(Duration::from_millis(10), stalled),
            Ok(false)
        );
    }

    #[test]
    fn room_follows_what_the_device_asks_for() {
        let buffer = Buffer::default();
        let mut out = vec![1.; 3 * PERIOD_SAMPLES];
        // The device has asked no earlier than this.
        let started = Instant::now();
        // Nothing is there yet: silence.
        buffer.give(&mut out);
        assert!(out.iter().all(|sample| *sample == 0.));
        for _ in 0..4 {
            assert_eq!(buffer.wait_for_room(Duration::ZERO, STALLED), Ok(true));
            buffer.put(&[0.5; PERIOD_SAMPLES]);
        }
        // Full: the device has its own period (60 ms here) and more to ask again.
        assert_eq!(buffer.wait_for_room(Duration::ZERO, STALLED), Ok(false));
        assert!(started.elapsed() >= Duration::from_millis(40));
        buffer.fail("unplugged".to_owned());
        assert_eq!(
            buffer.wait_for_room(LATE, STALLED),
            Err("unplugged".to_owned())
        );
    }
}
