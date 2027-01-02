// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The system's default output device, through `cpal`: WASAPI on Windows, ALSA on Linux.
//!
//! `cpal` asks for samples on a thread of its own. The mixer puts them into a [`Buffer`] and waits
//! while enough are there. A device that stops asking, as one that was unplugged may do without
//! a word, is given up after [`STALLED`].

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use crate::output::{Device, PERIOD_SAMPLES};

/// A device that has taken nothing for this long is gone.
const STALLED: Duration = Duration::from_millis(500);

#[derive(Default)]
struct Waiting {
    samples: VecDeque<f32>,
    /// The most samples that the device has asked for at once.
    asked: usize,
    /// Why the device cannot be used any more.
    gone: Option<String>,
}

/// What lies between the mixer and the device's thread.
#[derive(Default)]
struct Buffer {
    waiting: Mutex<Waiting>,
    changed: Condvar,
}

impl Buffer {
    fn lock(&self) -> MutexGuard<'_, Waiting> {
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Waits until there is less than what the device takes at once, and one period on top.
    fn wait_for_room(&self, patience: Duration) -> Result<(), String> {
        let deadline = Instant::now() + patience;
        let mut waiting = self.lock();
        loop {
            if let Some(why) = &waiting.gone {
                return Err(why.clone());
            }
            if waiting.samples.len() < waiting.asked + PERIOD_SAMPLES {
                return Ok(());
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err("the device takes nothing".to_owned());
            }
            waiting = self
                .changed
                .wait_timeout(waiting, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    fn put(&self, samples: &[f32]) {
        self.lock().samples.extend(samples);
    }

    /// Fills what the device asks for, with silence where there is nothing.
    fn give(&self, out: &mut [f32]) {
        let mut waiting = self.lock();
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

#[cfg(any(windows, all(target_os = "linux", not(target_env = "ohos"))))]
struct CpalDevice {
    buffer: Arc<Buffer>,
    /// Plays for as long as it lives.
    _stream: cpal::Stream,
}

#[cfg(any(windows, all(target_os = "linux", not(target_env = "ohos"))))]
impl Device for CpalDevice {
    fn wait(&mut self) -> Result<(), String> {
        self.buffer.wait_for_room(STALLED)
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

    use crate::sound::{CHANNELS, RATE};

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
        Ok::<_, cpal::Error>(CpalDevice {
            buffer,
            _stream: stream,
        })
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
    use super::*;

    #[test]
    fn a_device_that_takes_nothing_is_given_up() {
        let buffer = Buffer::default();
        buffer.wait_for_room(Duration::ZERO).unwrap();
        buffer.put(&[0.5; PERIOD_SAMPLES]);
        let started = Instant::now();
        assert!(buffer.wait_for_room(Duration::from_millis(50)).is_err());
        assert!(started.elapsed() >= Duration::from_millis(50));
        let mut out = [1.; 4];
        buffer.give(&mut out);
        assert_eq!(out, [0.5; 4]);
    }

    #[test]
    fn room_follows_what_the_device_asks_for() {
        let buffer = Buffer::default();
        let mut out = vec![1.; 3 * PERIOD_SAMPLES];
        // Nothing is there yet: silence.
        buffer.give(&mut out);
        assert!(out.iter().all(|sample| *sample == 0.));
        for _ in 0..4 {
            buffer.wait_for_room(Duration::ZERO).unwrap();
            buffer.put(&[0.5; PERIOD_SAMPLES]);
        }
        assert!(buffer.wait_for_room(Duration::ZERO).is_err());
        buffer.fail("unplugged".to_owned());
        assert_eq!(buffer.wait_for_room(STALLED), Err("unplugged".to_owned()));
    }
}
