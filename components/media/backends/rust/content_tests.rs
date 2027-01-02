// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::sync::Mutex;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use super::*;

/// What a pretended device was given, a period at a time, at the pace of a real one.
struct Heard(Sender<Vec<f32>>);

impl Device for Heard {
    fn wait(&mut self) -> Result<bool, String> {
        thread::sleep(Duration::from_millis(20));
        Ok(true)
    }

    fn play(&mut self, period: &[f32]) -> Result<(), String> {
        let _ = self.0.send(period.to_vec());
        Ok(())
    }
}

/// A mixer as the first process has it, and what its device is given.
fn first_process() -> (Arc<Mixer>, Receiver<Vec<f32>>) {
    let (sender, heard) = mpsc::channel();
    let sender = Mutex::new(sender);
    let mixer = Mixer::start(move || {
        let sender = sender.lock().expect("the sender").clone();
        Ok(Box::new(Heard(sender)) as Box<dyn Device>)
    })
    .expect("a mixer");
    (mixer, heard)
}

fn bytes(samples: &[f32]) -> Vec<u8> {
    samples
        .iter()
        .flat_map(|sample| sample.to_le_bytes())
        .collect()
}

/// The samples that are not silence, of what is heard until nothing comes for a while.
fn sound(heard: &Receiver<Vec<f32>>) -> Vec<f32> {
    let mut sound = Vec::new();
    let until = Instant::now() + Duration::from_secs(1);
    while let Ok(period) = heard.recv_timeout(until.saturating_duration_since(Instant::now())) {
        sound.extend(period.into_iter().filter(|sample| *sample != 0.));
    }
    sound
}

#[test]
fn what_a_process_writes_is_heard_and_held_within_limits() {
    let (mixer, heard) = first_process();
    let (reader, mut writer) = io::pipe().expect("a pipe");
    let _feeding = mixer.feed(reader).expect("a thread");
    let sent = bytes(&[0.5, -0.5, f32::NAN, f32::INFINITY, 9., -9., 0.25, 0.125]);
    // Cut in the middle of a frame and of a sample.
    writer.write_all(&sent[..5]).expect("written");
    thread::sleep(Duration::from_millis(100));
    writer.write_all(&sent[5..]).expect("written");
    assert_eq!(sound(&heard), [0.5, -0.5, 1., -1., 0.25, 0.125]);
}

/// A process cannot drown out the others: its samples are limited before they are added up.
#[test]
fn a_loud_process_is_limited_before_the_sounds_are_added_up() {
    // No thread plays: the test takes the period itself.
    let mixer = Arc::new(Mixer::default());
    let (reader, mut writer) = io::pipe().expect("a pipe");
    let _feeding = mixer.feed(reader).expect("a thread");
    let mut other = mixer.stream();
    other.write(&[-0.5; PERIOD_SAMPLES]);
    writer
        .write_all(&bytes(&[9.; PERIOD_SAMPLES]))
        .expect("written");
    // Until the process's samples wait beside the others.
    thread::sleep(Duration::from_millis(200));
    let mut period = vec![0.; PERIOD_SAMPLES];
    assert!(mixer.take(&mut period));
    assert!(
        period.iter().all(|sample| *sample == 0.5),
        "{:?}",
        &period[..2]
    );
}

#[test]
fn a_process_that_writes_without_end_waits() {
    let (mixer, heard) = first_process();
    let (reader, mut writer) = io::pipe().expect("a pipe");
    let _feeding = mixer.feed(reader).expect("a thread");
    let (written, count) = mpsc::channel();
    thread::spawn(move || {
        while writer.write_all(&bytes(&[0.5; PERIOD_SAMPLES])).is_ok() {
            let _ = written.send(());
        }
    });
    thread::sleep(Duration::from_secs(1));
    // 50 periods in a second are played; what the pipe and the queues hold comes on top.
    let count = count.try_iter().count();
    assert!((20..90).contains(&count), "{count} periods were taken");
    drop(heard);
}

#[test]
fn a_muted_process_is_taken_and_not_heard() {
    let (mixer, heard) = first_process();
    let (reader, mut writer) = io::pipe().expect("a pipe");
    let feeding = mixer.feed(reader).expect("a thread");
    feeding.set_muted(true);
    writer
        .write_all(&bytes(&[0.5; PERIOD_SAMPLES]))
        .expect("written");
    assert_eq!(sound(&heard), [0.; 0]);
    feeding.set_muted(false);
    writer.write_all(&bytes(&[0.5, 0.5])).expect("written");
    assert_eq!(sound(&heard), [0.5, 0.5]);
}

/// A writing end that was passed on keeps the pipe open after its process has ended.
#[test]
fn the_sound_ends_with_the_process_while_the_pipe_has_a_writer() {
    let (mixer, heard) = first_process();
    let (reader, mut writer) = io::pipe().expect("a pipe");
    let feeding = mixer.feed(reader).expect("a thread");
    drop(feeding);
    let (failed, ended) = mpsc::channel();
    thread::spawn(move || {
        while writer.write_all(&bytes(&[0.5; PERIOD_SAMPLES])).is_ok() {
            thread::sleep(Duration::from_millis(20));
        }
        let _ = failed.send(());
    });
    assert_eq!(sound(&heard), [0.; 0]);
    ended
        .recv_timeout(Duration::from_secs(5))
        .expect("the reading end is closed");
}

#[test]
fn the_sound_ends_also_while_its_thread_waits_for_the_mixer() {
    // A device that takes nothing for good: the mixer's `open` never answers, so that the queue
    // stays full between two periods.
    let mixer = Arc::new(Mixer::default());
    let (reader, mut writer) = io::pipe().expect("a pipe");
    let feeding = mixer.feed(reader).expect("a thread");
    let (failed, ended) = mpsc::channel();
    thread::spawn(move || {
        while writer.write_all(&bytes(&[0.5; PERIOD_SAMPLES])).is_ok() {}
        let _ = failed.send(());
    });
    assert!(ended.recv_timeout(Duration::from_millis(500)).is_err());
    drop(feeding);
    ended
        .recv_timeout(Duration::from_secs(5))
        .expect("the reading end is closed");
}

/// The whole way: the mixer of a content process, the pipe and the mixer of the first process.
#[test]
fn a_content_process_goes_at_the_pace_of_the_device() {
    let (first, heard) = first_process();
    let (reader, writer) = io::pipe().expect("a pipe");
    let _feeding = first.feed(reader).expect("a thread");
    let pipe = Arc::new(writer);
    let content = Mixer::start(move || PipeDevice::open(pipe.clone())).expect("a mixer");
    let mut stream = content.stream();
    let started = Instant::now();
    // One second of sound.
    for _ in 0..50 {
        stream.write(&[0.5; PERIOD_SAMPLES]);
    }
    let took = started.elapsed();
    assert!(took >= Duration::from_millis(700), "{took:?}");
    assert!(took < Duration::from_secs(3), "{took:?}");
    let heard = sound(&heard);
    assert_eq!(heard.len(), 50 * PERIOD_SAMPLES);
    assert!(heard.iter().all(|sample| *sample == 0.5));
}

/// With nothing reading, a content process's mixer has little on the way and its clock goes on.
#[cfg(target_os = "linux")]
#[test]
fn a_pipe_that_nobody_reads_holds_little_and_holds_up_nothing() {
    let (reader, writer) = io::pipe().expect("a pipe");
    let pipe = Arc::new(writer);
    let mut device = PipeDevice {
        pipe: pipe.clone(),
        bytes: Vec::new(),
        full_since: None,
    };
    let period = [0.5; PERIOD_SAMPLES];
    let mut taken = 0;
    while device.wait() == Ok(true) {
        device.play(&period).expect("written");
        taken += 1;
        assert!(taken < 5, "the pipe was filled");
    }
    assert_eq!(taken, 2);
    drop(reader);
}

/// With nothing reading, sound goes on at its own pace: the wait for room is not begun anew for
/// each period.
#[cfg(target_os = "linux")]
#[test]
fn sound_that_nobody_reads_takes_about_its_own_length() {
    let (reader, writer) = io::pipe().expect("a pipe");
    let pipe = Arc::new(writer);
    let content = Mixer::start(move || PipeDevice::open(pipe.clone())).expect("a mixer");
    let mut stream = content.stream();
    let started = Instant::now();
    // One second of sound.
    for _ in 0..50 {
        stream.write(&[0.5; PERIOD_SAMPLES]);
    }
    let took = started.elapsed();
    assert!(took < Duration::from_secs(4), "{took:?}");
    drop(reader);
}

/// What is written while the first process opens its device waits for it.
#[test]
fn nothing_is_lost_while_the_first_process_opens_its_device() {
    let (sender, heard) = mpsc::channel();
    let sender = Mutex::new(sender);
    let first = Mixer::start(move || {
        thread::sleep(Duration::from_millis(300));
        let sender = sender.lock().expect("the sender").clone();
        Ok(Box::new(Heard(sender)) as Box<dyn Device>)
    })
    .expect("a mixer");
    let (reader, writer) = io::pipe().expect("a pipe");
    let _feeding = first.feed(reader).expect("a thread");
    let pipe = Arc::new(writer);
    let content = Mixer::start(move || PipeDevice::open(pipe.clone())).expect("a mixer");
    let mut stream = content.stream();
    for _ in 0..50 {
        stream.write(&[0.5; PERIOD_SAMPLES]);
    }
    assert_eq!(sound(&heard).len(), 50 * PERIOD_SAMPLES);
}
