// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The mixer with devices that are made up.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use super::{Device, Mixer, PERIOD, PERIOD_SAMPLES, Stream};
use crate::device::{Buffer, Buffered};
use crate::player::Output;

/// What the devices of one test saw.
#[derive(Default)]
struct Seen {
    opened: AtomicUsize,
    closed: AtomicUsize,
    heard: Mutex<Vec<f32>>,
}

/// Takes a period every 20 ms, and is unplugged after `lasts` of them.
struct Fake {
    seen: Arc<Seen>,
    lasts: usize,
}

impl Device for Fake {
    fn wait(&mut self) -> Result<bool, String> {
        thread::sleep(PERIOD);
        match self.lasts {
            0 => Err("unplugged".to_owned()),
            _ => Ok(true),
        }
    }

    fn play(&mut self, period: &[f32]) -> Result<(), String> {
        self.lasts -= 1;
        self.seen.heard.lock().unwrap().extend_from_slice(period);
        Ok(())
    }
}

impl Drop for Fake {
    fn drop(&mut self) {
        self.seen.closed.fetch_add(1, Ordering::SeqCst);
    }
}

fn mixer(lasts: usize) -> (Arc<Mixer>, Arc<Seen>) {
    let seen = Arc::new(Seen::default());
    let opened = seen.clone();
    let mixer = Mixer::start(move || {
        opened.opened.fetch_add(1, Ordering::SeqCst);
        Ok(Box::new(Fake {
            seen: opened.clone(),
            lasts,
        }) as Box<dyn Device>)
    })
    .unwrap();
    (mixer, seen)
}

/// Writes `periods` periods as a player does, and says how long that took.
fn write(stream: &mut Stream, level: f32, periods: usize) -> Duration {
    let started = Instant::now();
    for _ in 0..periods * 2 {
        stream.write(&[level; PERIOD_SAMPLES / 2]);
    }
    started.elapsed()
}

#[test]
fn players_are_added_up_and_clamped() {
    for (first, second, sum) in [(0.25, 0.5, 0.75), (0.75, 0.5, 1.)] {
        let (mixer, seen) = mixer(usize::MAX);
        let mut streams = [mixer.stream(), mixer.stream()];
        thread::scope(|scope| {
            for (stream, level) in streams.iter_mut().zip([first, second]) {
                scope.spawn(move || write(stream, level, 20));
            }
        });
        thread::sleep(Duration::from_millis(200));
        let heard = seen.heard.lock().unwrap();
        let together = heard.iter().filter(|sample| **sample == sum).count();
        assert!(together >= 10 * PERIOD_SAMPLES, "{together}");
        assert!(heard.iter().all(|sample| *sample <= 1.));
        assert_eq!(seen.opened.load(Ordering::SeqCst), 1);
    }
}

/// One second of sound takes about a second, whatever becomes of the device.
fn assert_goes_on(took: Duration) {
    assert!(
        took > Duration::from_millis(700) && took < Duration::from_secs(5),
        "{took:?}"
    );
}

#[test]
fn without_a_device_the_sound_is_taken_at_its_pace() {
    let mixer = Mixer::start(|| Err("none".to_owned())).unwrap();
    assert_goes_on(write(&mut mixer.stream(), 0.5, 50));
}

#[test]
fn an_unplugged_device_does_not_stop_the_clock() {
    let (mixer, seen) = mixer(5);
    // 2.5 s: a device is looked for again after one.
    let took = write(&mut mixer.stream(), 0.5, 125);
    assert!(
        took > Duration::from_millis(2000) && took < Duration::from_secs(8),
        "{took:?}"
    );
    assert!(seen.opened.load(Ordering::SeqCst) >= 2);
    assert!(seen.closed.load(Ordering::SeqCst) >= 1);
}

#[test]
fn a_device_that_never_opens_holds_up_nothing() {
    let opened = Arc::new(AtomicUsize::new(0));
    let count = opened.clone();
    let mixer = Mixer::start(move || {
        count.fetch_add(1, Ordering::SeqCst);
        loop {
            thread::park();
        }
    })
    .unwrap();
    let took = write(&mut mixer.stream(), 0.5, 100);
    assert!(
        took > Duration::from_millis(1700) && took < Duration::from_secs(8),
        "{took:?}"
    );
    // One that hangs is not followed by another.
    assert_eq!(opened.load(Ordering::SeqCst), 1);
}

#[test]
fn the_device_is_closed_in_silence_and_opened_again() {
    let (mixer, seen) = mixer(usize::MAX);
    assert_eq!(seen.opened.load(Ordering::SeqCst), 0);
    let mut stream = mixer.stream();
    write(&mut stream, 0.5, 5);
    thread::sleep(Duration::from_millis(3500));
    assert_eq!(seen.closed.load(Ordering::SeqCst), 1);
    write(&mut stream, 0.5, 5);
    thread::sleep(Duration::from_millis(100));
    assert_eq!(seen.opened.load(Ordering::SeqCst), 2);
}

/// A stream that never finishes closing.
struct Hangs;

impl Drop for Hangs {
    fn drop(&mut self) {
        loop {
            thread::park();
        }
    }
}

/// A mixer on the buffer that the real device has. Each opening gives a new one, with the stream
/// that `stream` makes for it.
fn buffered<S: Send + 'static>(
    stream: impl Fn(Arc<Buffer>) -> S + Send + Sync + 'static,
) -> (Arc<Mixer>, Arc<AtomicUsize>) {
    let opened = Arc::new(AtomicUsize::new(0));
    let count = opened.clone();
    let mixer = Mixer::start(move || {
        count.fetch_add(1, Ordering::SeqCst);
        let buffer = Arc::new(Buffer::default());
        let stream = stream(buffer.clone());
        Ok(Box::new(Buffered::started(buffer, stream)) as Box<dyn Device>)
    })
    .unwrap();
    (mixer, opened)
}

#[test]
fn a_device_that_takes_nothing_does_not_slow_the_clock() {
    let (mixer, opened) = buffered(|_| ());
    // 3 s of sound: less than it takes to give the device up.
    let took = write(&mut mixer.stream(), 0.5, 150);
    assert!(
        took > Duration::from_millis(2500) && took < Duration::from_millis(4000),
        "{took:?}"
    );
    assert_eq!(opened.load(Ordering::SeqCst), 1);
}

#[test]
fn a_device_that_first_takes_after_a_second_is_heard() {
    let heard = Arc::new(AtomicUsize::new(0));
    let count = heard.clone();
    let (mixer, opened) = buffered(move |buffer| {
        let count = count.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_secs(1));
            loop {
                let mut out = [0.; PERIOD_SAMPLES];
                buffer.give(&mut out);
                let loud = out.iter().filter(|sample| **sample == 0.5).count();
                count.fetch_add(loud, Ordering::SeqCst);
                thread::sleep(PERIOD);
            }
        });
    });
    let took = write(&mut mixer.stream(), 0.5, 150);
    assert!(
        took > Duration::from_millis(2500) && took < Duration::from_millis(4500),
        "{took:?}"
    );
    let heard = heard.load(Ordering::SeqCst);
    assert!(heard >= 50 * PERIOD_SAMPLES, "{heard}");
    assert_eq!(opened.load(Ordering::SeqCst), 1);
}

#[test]
fn a_device_is_given_up_and_closing_it_holds_up_nothing() {
    let (mixer, opened) = buffered(|_| Hangs);
    // 8 s of sound: given up after 5, and another is opened.
    let took = write(&mut mixer.stream(), 0.5, 400);
    assert!(
        took > Duration::from_millis(7000) && took < Duration::from_millis(9500),
        "{took:?}"
    );
    assert!(opened.load(Ordering::SeqCst) >= 2);
}

/// The sound has ended, and the device has been given up on, before its opening answers.
#[test]
fn a_device_that_opens_after_the_sound_has_ended_is_closed() {
    let seen = Arc::new(Seen::default());
    let opened = seen.clone();
    let mixer = Mixer::start(move || {
        opened.opened.fetch_add(1, Ordering::SeqCst);
        thread::sleep(Duration::from_secs(4));
        Ok(Box::new(Fake {
            seen: opened.clone(),
            lasts: usize::MAX,
        }) as Box<dyn Device>)
    })
    .unwrap();
    // The stream stays, as that of a paused player does.
    let mut stream = mixer.stream();
    write(&mut stream, 0.5, 1);
    thread::sleep(Duration::from_secs(6));
    assert_eq!(seen.opened.load(Ordering::SeqCst), 1);
    assert_eq!(seen.closed.load(Ordering::SeqCst), 1);
}
