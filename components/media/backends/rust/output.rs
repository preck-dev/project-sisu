// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The sound of all players of this process, added up and played on one output device.
//!
//! **Only a process that may have the device opens it** (`docs/design/media-rust.md`): a content
//! process never does. Its mixer has the pipe to the first process in the place of a device
//! ([`crate::content`]).
//!
//! One thread takes a period from the players and gives it to the device. While there is no device,
//! because there is none to open or it was taken away, and while the device takes nothing, the
//! samples are taken at their own pace and dropped, so that the players' clocks go on. A device is
//! looked for again every second. It is opened and closed on threads of their own: a sound server
//! that does not answer holds up nothing.

use std::collections::{HashMap, VecDeque};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use crate::player::Output;
use crate::sound::{CHANNELS, RATE};

/// The frames that are taken at once: 20 ms.
pub const PERIOD_FRAMES: usize = RATE as usize / 50;
pub(crate) const PERIOD_SAMPLES: usize = PERIOD_FRAMES * CHANNELS;
const PERIOD: Duration = Duration::from_millis(20);
/// The samples of one player that wait for the mixer before its thread waits.
const QUEUE: usize = 2 * PERIOD_SAMPLES;
/// How long the mixer waits for a player that is playing to bring the rest of a period.
const REFILL: Duration = Duration::from_millis(10);
/// The periods without a sample after which the device is closed: 2 s.
const QUIET_PERIODS: u32 = 100;
/// How often a device is looked for while there is none.
const RETRY: Duration = Duration::from_secs(1);
/// How long the first sound waits for the device before it is taken without one.
const OPEN_WAIT: Duration = Duration::from_millis(500);

/// A sound device. Its format is interleaved stereo at [`RATE`].
pub trait Device: Send {
    /// Waits until the device wants the next period: `true`. `false`: it takes nothing at the
    /// moment, and does not hold up the caller. An error: the device is gone.
    fn wait(&mut self) -> Result<bool, String>;
    /// Gives it the period that it wanted.
    fn play(&mut self, period: &[f32]) -> Result<(), String>;
}

/// Opens the device that is the system's default now.
type Open = dyn Fn() -> Result<Box<dyn Device>, String> + Send + Sync;

#[derive(Default)]
struct Queue {
    samples: VecDeque<f32>,
    /// The mixer took samples from it the last time.
    live: bool,
}

#[derive(Default)]
struct Mixing {
    queues: HashMap<u64, Queue>,
    last: u64,
}

impl Mixing {
    fn has_sound(&self) -> bool {
        self.queues.values().any(|queue| !queue.samples.is_empty())
    }
}

#[derive(Default)]
pub struct Mixer {
    mixing: Mutex<Mixing>,
    changed: Condvar,
}

impl Mixer {
    /// Starts the thread that plays. `open` is not called before there is sound.
    pub fn start(
        open: impl Fn() -> Result<Box<dyn Device>, String> + Send + Sync + 'static,
    ) -> std::io::Result<Arc<Mixer>> {
        let mixer = Arc::new(Mixer::default());
        let playing = mixer.clone();
        let open: Arc<Open> = Arc::new(open);
        thread::Builder::new()
            .name("MediaMixer".to_owned())
            .spawn(move || playing.run(open))?;
        Ok(mixer)
    }

    /// The way of one player's sound into the mix.
    pub fn stream(self: &Arc<Self>) -> Stream {
        let mut mixing = self.lock();
        mixing.last += 1;
        let number = mixing.last;
        mixing.queues.insert(number, Queue::default());
        Stream {
            mixer: self.clone(),
            number,
        }
    }

    fn lock(&self) -> MutexGuard<'_, Mixing> {
        self.mixing.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn wait<'a>(&self, mixing: MutexGuard<'a, Mixing>) -> MutexGuard<'a, Mixing> {
        self.changed
            .wait(mixing)
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Adds up one period of all players; where a player has nothing there is silence. `false`:
    /// no player had anything.
    pub(crate) fn take(&self, period: &mut [f32]) -> bool {
        let mut mixing = self.lock();
        let deadline = Instant::now() + REFILL;
        while mixing
            .queues
            .values()
            .any(|queue| queue.live && queue.samples.len() < PERIOD_SAMPLES)
        {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            mixing = self
                .changed
                .wait_timeout(mixing, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        period.fill(0.);
        let mut any = false;
        for queue in mixing.queues.values_mut() {
            let count = queue.samples.len().min(period.len());
            for (sum, sample) in period.iter_mut().zip(queue.samples.drain(..count)) {
                *sum += sample;
            }
            queue.live = count > 0;
            any |= queue.live;
        }
        drop(mixing);
        self.changed.notify_all();
        for sample in period {
            *sample = sample.clamp(-1., 1.);
        }
        any
    }

    fn run(&self, open: Arc<Open>) {
        let mut period = vec![0.; PERIOD_SAMPLES];
        // An attempt to open that has not answered, which may outlive a stretch of sound.
        let mut opening: Option<Receiver<Result<Box<dyn Device>, String>>> = None;
        let mut told = false;
        loop {
            let mut mixing = self.lock();
            while !mixing.has_sound() {
                let Some(answer) = &opening else {
                    mixing = self.wait(mixing);
                    continue;
                };
                // A device that opens now that the sound has ended is closed again.
                if matches!(answer.try_recv(), Err(mpsc::TryRecvError::Empty)) {
                    mixing = self
                        .changed
                        .wait_timeout(mixing, RETRY)
                        .unwrap_or_else(PoisonError::into_inner)
                        .0;
                } else {
                    opening = None;
                }
            }
            drop(mixing);

            let mut device: Option<Box<dyn Device>> = None;
            let mut looked: Option<Instant> = None;
            let mut quiet = 0;
            // When the next period is due while there is no device.
            let mut due = Instant::now();
            while quiet < QUIET_PERIODS {
                if device.is_none() {
                    let mut patience = Duration::ZERO;
                    if opening.is_none() && looked.is_none_or(|looked| looked.elapsed() >= RETRY) {
                        patience = if looked.is_none() {
                            OPEN_WAIT
                        } else {
                            Duration::ZERO
                        };
                        looked = Some(Instant::now());
                        opening = open_aside(open.clone());
                    }
                    if let Some(answer) = &opening {
                        match answer.recv_timeout(patience) {
                            Ok(Ok(opened)) => {
                                device = Some(opened);
                                opening = None;
                                told = false;
                            },
                            Ok(Err(error)) => {
                                if !told {
                                    log::warn!("No sound device: {error}");
                                    told = true;
                                }
                                opening = None;
                            },
                            Err(mpsc::RecvTimeoutError::Timeout) => {},
                            Err(mpsc::RecvTimeoutError::Disconnected) => opening = None,
                        }
                    }
                }
                let wanted = match device.as_mut().map(|device| device.wait()) {
                    Some(Ok(wanted)) => wanted,
                    Some(Err(error)) => {
                        log::warn!("The sound device is gone: {error}");
                        device = None;
                        false
                    },
                    None => false,
                };
                if wanted {
                    due = Instant::now();
                } else {
                    thread::sleep(due.saturating_duration_since(Instant::now()));
                    // What is missed by more than a few periods is not caught up with.
                    let behind = Instant::now().checked_sub(5 * PERIOD).unwrap_or(due);
                    due = due.max(behind) + PERIOD;
                }
                quiet = if self.take(&mut period) { 0 } else { quiet + 1 };
                if wanted &&
                    let Some(Err(error)) = device.as_mut().map(|device| device.play(&period))
                {
                    log::warn!("The sound device is gone: {error}");
                    device = None;
                }
            }
        }
    }
}

/// Calls `open` on a thread of its own. `None`: there is no thread.
fn open_aside(open: Arc<Open>) -> Option<Receiver<Result<Box<dyn Device>, String>>> {
    let (sender, receiver) = mpsc::channel();
    thread::Builder::new()
        .name("MediaDevice".to_owned())
        .spawn(move || {
            let opened = open().map(|device| Box::new(Aside(Some(device))) as Box<dyn Device>);
            // The mixer may be gone.
            let _ = sender.send(opened);
        })
        .ok()?;
    Some(receiver)
}

/// A device that is closed on a thread of its own: closing may wait for a sound server that does
/// not answer.
struct Aside(Option<Box<dyn Device>>);

impl Device for Aside {
    fn wait(&mut self) -> Result<bool, String> {
        self.0.as_mut().map_or(Ok(false), |device| device.wait())
    }

    fn play(&mut self, period: &[f32]) -> Result<(), String> {
        self.0.as_mut().map_or(Ok(()), |device| device.play(period))
    }
}

impl Drop for Aside {
    fn drop(&mut self) {
        if let Some(device) = self.0.take() {
            // Without a thread it is closed here.
            let _ = thread::Builder::new()
                .name("MediaDevice".to_owned())
                .spawn(move || drop(device));
        }
    }
}

/// See [`Mixer::stream`]. Dropping it takes what waits out of the mix.
pub struct Stream {
    mixer: Arc<Mixer>,
    number: u64,
}

impl Stream {
    /// What takes this stream out of the mix from another thread, also while a
    /// [`write`](Output::write) waits.
    pub(crate) fn remover(&self) -> impl FnOnce() + Send + 'static {
        let (mixer, number) = (self.mixer.clone(), self.number);
        move || mixer.remove(number)
    }
}

impl Mixer {
    fn remove(&self, number: u64) {
        self.lock().queues.remove(&number);
        self.changed.notify_all();
    }
}

impl Output for Stream {
    /// Waits while enough of this player's sound waits already: the player then goes at the pace
    /// of the mixer, which is the device's.
    fn write(&mut self, frames: &[f32]) {
        let mut mixing = self.mixer.lock();
        while let Some(queue) = mixing.queues.get_mut(&self.number) {
            if queue.samples.len() < QUEUE {
                queue.samples.extend(frames);
                break;
            }
            mixing = self.mixer.wait(mixing);
        }
        drop(mixing);
        self.mixer.changed.notify_all();
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.mixer.remove(self.number);
    }
}

#[cfg(test)]
#[path = "output_tests.rs"]
mod tests;
