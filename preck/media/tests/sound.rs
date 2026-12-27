// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The sound of a media process (issue #460): both ends of the pipe, with pretended devices.
//! Section 8.4 of `docs/design/process-broker/454-media-process.md` names the first four tests.

#![cfg(target_os = "linux")]

use std::collections::VecDeque;
use std::fs::File;
use std::io::Write;
use std::os::fd::{AsRawFd, OwnedFd};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use preck_media::sound::{
    Device, FRAME_BYTES, Mixer, PERIOD, PERIOD_FRAMES, Period, RATE, Reader, pipe, play, start,
};

fn ends() -> (Reader, File) {
    let (read, write) = pipe().expect("a pipe");
    (Reader::new(read), File::from(write))
}

fn silent() -> Box<Period> {
    Box::new([0.0; PERIOD_FRAMES * 2])
}

fn bytes_of(samples: &[f32]) -> Vec<u8> {
    samples
        .iter()
        .flat_map(|sample| sample.to_le_bytes())
        .collect()
}

/// Frames whose left and right samples differ, so that swapped channels show.
fn marked(frames: usize) -> Vec<f32> {
    (0..frames)
        .flat_map(|frame| [frame as f32 / 1000.0, -(frame as f32) / 1000.0 - 0.001])
        .collect()
}

#[test]
fn samples_written_in_pieces_arrive_unchanged() {
    let (mut reader, mut writer) = ends();
    let samples = marked(10);
    let bytes = bytes_of(&samples);
    let mut period = silent();
    let mut arrived = Vec::new();
    // 3 bytes, then pieces that end inside a frame, then the rest.
    let mut start = 0;
    for end in [3, 7, 9, 30, 31, bytes.len()] {
        writer.write_all(&bytes[start..end]).unwrap();
        start = end;
        let frames = reader.read(&mut period).expect("the writer is there");
        arrived.extend_from_slice(&period[..frames * 2]);
    }
    assert_eq!(arrived, samples);
}

#[test]
fn a_writer_that_stops_gives_silence_and_one_that_is_gone_ends_the_stream() {
    let (mut reader, mut writer) = ends();
    writer.write_all(&bytes_of(&[0.5; 8])).unwrap();
    let mut period = silent();
    assert_eq!(reader.read(&mut period), Some(4));
    assert_eq!(&period[..8], &[0.5; 8]);
    assert!(period[8..].iter().all(|sample| *sample == 0.0));
    // A reader that waited for the writer would stay here.
    let start = Instant::now();
    assert_eq!(reader.read(&mut period), Some(0));
    assert!(start.elapsed() < Duration::from_millis(100));
    assert!(period.iter().all(|sample| *sample == 0.0));
    drop(writer);
    assert_eq!(reader.read(&mut period), None);
}

#[test]
fn what_is_not_a_sample_is_silence_and_each_is_held_within_one() {
    let (mut reader, mut writer) = ends();
    writer
        .write_all(&bytes_of(&[
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            7.0,
            -7.0,
            0.25,
        ]))
        .unwrap();
    let mut period = silent();
    assert_eq!(reader.read(&mut period), Some(3));
    assert_eq!(&period[..6], &[0.0, 0.0, 0.0, 1.0, -1.0, 0.25]);
}

#[test]
fn a_muted_stream_is_silent_at_full_scale() {
    let (mut reader, writer) = ends();
    reader.muted().store(true, Ordering::Relaxed);
    let writing = flood(writer, 1.0);
    let mut period = silent();
    let mut taken = 0;
    let start = Instant::now();
    while taken < 20 * PERIOD_FRAMES && start.elapsed() < Duration::from_secs(10) {
        taken += reader.read(&mut period).expect("the writer is there");
        assert!(period.iter().all(|sample| *sample == 0.0));
    }
    // It is read all the same: the media process's clock goes on.
    assert!(taken >= 20 * PERIOD_FRAMES);
    reader.muted().store(false, Ordering::Relaxed);
    assert!(reader.read(&mut period).is_some());
    assert_eq!(period[0], 1.0);
    drop(reader);
    writing.join().unwrap();
}

/// Writes `value` without end, until the reader is gone. Returns the thread.
fn flood(mut writer: File, value: f32) -> thread::JoinHandle<()> {
    let block = bytes_of(&vec![value; 64 * 1024]);
    thread::spawn(move || while writer.write_all(&block).is_ok() {})
}

/// The first process under a media process that writes without end: what it holds is one period,
/// the writer waits, and no read of the first process waits.
#[test]
fn a_flood_neither_blocks_the_reader_nor_grows_its_memory() {
    let (mut reader, mut writer) = ends();
    // SAFETY: `fcntl` takes numbers only.
    #[expect(unsafe_code)]
    let capacity = unsafe { libc::fcntl(writer.as_raw_fd(), libc::F_GETPIPE_SZ) } as u64;
    let written = Arc::new(AtomicU64::new(0));
    let counted = written.clone();
    let writing = thread::spawn(move || {
        let block = bytes_of(&[0.5; 1024]);
        while writer.write_all(&block).is_ok() {
            counted.fetch_add(block.len() as u64, Ordering::SeqCst);
        }
    });
    let mut period = silent();
    let mut taken = 0u64;
    let mut longest = Duration::ZERO;
    for round in 0..200 {
        // Every so often the writer has the time to fill the pipe.
        if round % 10 == 0 {
            thread::sleep(PERIOD);
        }
        let start = Instant::now();
        let frames = reader.read(&mut period).expect("the writer is there");
        longest = longest.max(start.elapsed());
        assert!(frames <= PERIOD_FRAMES);
        taken += (frames * FRAME_BYTES) as u64;
        // The rest waits in the writer, not here: it is ahead by what the pipe holds at most.
        let ahead = written.load(Ordering::SeqCst).saturating_sub(taken);
        assert!(ahead <= capacity, "{ahead} bytes ahead of {capacity}");
    }
    // Not `eprintln!`, which the test harness keeps back: the log of the checks shows the figure.
    let _ = writeln!(
        std::io::stderr(),
        "the longest of 200 reads under a flood took {longest:?}"
    );
    assert!(longest < Duration::from_millis(100), "{longest:?}");
    drop(reader);
    writing.join().unwrap();
}

/// What a pretended device has done.
#[derive(Default)]
struct Heard {
    /// How often a device was opened and how often one was closed.
    opened: u32,
    closed: u32,
    samples: Vec<f32>,
    /// The device is there to be opened.
    there: bool,
}

/// A device that asks for a period every 20 ms.
struct Pretended {
    heard: Arc<Mutex<Heard>>,
    due: Instant,
}

impl Device for Pretended {
    fn wait(&mut self) -> Result<(), String> {
        thread::sleep(self.due.saturating_duration_since(Instant::now()));
        self.due = self.due.max(Instant::now() - PERIOD) + PERIOD;
        if self.heard.lock().unwrap().there {
            Ok(())
        } else {
            Err("taken away".to_owned())
        }
    }

    fn play(&mut self, period: &Period) -> Result<(), String> {
        self.heard.lock().unwrap().samples.extend_from_slice(period);
        Ok(())
    }
}

impl Drop for Pretended {
    fn drop(&mut self) {
        self.heard.lock().unwrap().closed += 1;
    }
}

/// Opens a [`Pretended`] device while `heard` says that there is one.
fn pretended(heard: Arc<Mutex<Heard>>) -> impl FnMut() -> Result<Box<dyn Device>, String> + Send {
    move || {
        let mut told = heard.lock().unwrap();
        if !told.there {
            return Err("none".to_owned());
        }
        told.opened += 1;
        Ok(Box::new(Pretended {
            heard: heard.clone(),
            due: Instant::now(),
        }) as Box<dyn Device>)
    }
}

fn play_on_a_thread(reader: Reader, heard: Arc<Mutex<Heard>>) -> thread::JoinHandle<()> {
    thread::spawn(move || play(reader, pretended(heard)))
}

fn until(what: &str, mut is_so: impl FnMut() -> bool) {
    let start = Instant::now();
    while !is_so() {
        assert!(start.elapsed() < Duration::from_secs(10), "{what}");
        thread::sleep(Duration::from_millis(10));
    }
}

/// Writes value without end and counts the bytes that went into the pipe.
fn counted_flood(
    mut writer: File,
    value: Arc<Mutex<f32>>,
) -> (Arc<AtomicU64>, thread::JoinHandle<()>) {
    let written = Arc::new(AtomicU64::new(0));
    let counted = written.clone();
    let writing = thread::spawn(move || {
        loop {
            let block = bytes_of(&[*value.lock().unwrap(); 1024]);
            if writer.write_all(&block).is_err() {
                return;
            }
            counted.fetch_add(block.len() as u64, Ordering::SeqCst);
        }
    });
    (written, writing)
}

/// The bytes that go through the pipe in a second.
fn rate_of(written: &AtomicU64) -> u64 {
    let (start, before) = (Instant::now(), written.load(Ordering::SeqCst));
    thread::sleep(Duration::from_secs(1));
    let bytes = written.load(Ordering::SeqCst) - before;
    (bytes as f64 / start.elapsed().as_secs_f64()) as u64
}

/// Without a device, with one, after it is taken away and when one comes back, the sound goes
/// through the pipe at its own pace, and a device gets what is current.
#[test]
fn a_device_that_comes_and_goes() {
    let (reader, writer) = ends();
    let heard = Arc::new(Mutex::new(Heard::default()));
    let value = Arc::new(Mutex::new(0.25));
    let (written, writing) = counted_flood(writer, value.clone());
    // Not joined: it ends with the writer, which ends with the test's process.
    play_on_a_thread(reader, heard.clone());
    let expected = u64::from(RATE) * FRAME_BYTES as u64;
    let near = |rate: u64| rate > expected * 7 / 10 && rate < expected * 13 / 10;

    thread::sleep(Duration::from_millis(200));
    let rate = rate_of(&written);
    assert!(
        near(rate),
        "without a device: {rate} of {expected} bytes a second"
    );

    heard.lock().unwrap().there = true;
    until("a device that comes is used", || {
        heard.lock().unwrap().samples.last() == Some(&0.25)
    });
    let rate = rate_of(&written);
    assert!(
        near(rate),
        "with a device: {rate} of {expected} bytes a second"
    );

    heard.lock().unwrap().there = false;
    until("a device that goes is closed", || {
        heard.lock().unwrap().closed == 1
    });
    let rate = rate_of(&written);
    assert!(
        near(rate),
        "after it went: {rate} of {expected} bytes a second"
    );

    *value.lock().unwrap() = 0.75;
    thread::sleep(Duration::from_secs(1));
    let before = heard.lock().unwrap().samples.len();
    heard.lock().unwrap().there = true;
    until("a device that comes back is used", || {
        heard.lock().unwrap().samples.len() > before + PERIOD_FRAMES * 2
    });
    // What was current when it came back, not what was written while it was away.
    assert_eq!(heard.lock().unwrap().samples[before], 0.75);
    assert_eq!(heard.lock().unwrap().opened, 2);
    drop(writing);
}

#[test]
fn the_device_is_closed_while_nothing_comes() {
    let (reader, mut writer) = ends();
    let heard = Arc::new(Mutex::new(Heard {
        there: true,
        ..Default::default()
    }));
    let playing = play_on_a_thread(reader, heard.clone());
    // Nothing has come: no device yet.
    thread::sleep(Duration::from_millis(100));
    assert_eq!(heard.lock().unwrap().opened, 0);
    writer.write_all(&bytes_of(&[0.5; 64])).unwrap();
    until("the device is closed after 2 s of nothing", || {
        heard.lock().unwrap().closed == 1
    });
    writer.write_all(&bytes_of(&[0.5; 64])).unwrap();
    until("the next sound opens it again", || {
        heard.lock().unwrap().opened == 2
    });
    drop(writer);
    playing.join().unwrap();
}

/// A media process that was taken over can pass the writing end on, so that it stays open after
/// the process is killed. `writer` stands for that other holder.
#[test]
fn a_stop_ends_a_thread_that_sleeps_while_the_writing_end_is_held() {
    let (reader, mut writer) = ends();
    // Held by the thread, and dropped when it ends.
    let token = Arc::new(());
    let held = token.clone();
    let mut open = pretended(Default::default());
    let playing = start(thread::Builder::new(), reader, move || {
        let _ = &held;
        open()
    })
    .expect("a thread");
    thread::sleep(Duration::from_millis(100));
    assert_eq!(Arc::strong_count(&token), 2);
    drop(playing);
    until("the thread ends", || Arc::strong_count(&token) == 1);
    // Its end of the pipe is closed with it.
    assert!(writer.write_all(&[0]).is_err());
}

#[test]
fn a_stop_ends_a_thread_under_a_flood() {
    let (reader, writer) = ends();
    let heard = Arc::new(Mutex::new(Heard {
        there: true,
        ..Default::default()
    }));
    let (_, writing) = counted_flood(writer, Arc::new(Mutex::new(0.5)));
    let playing =
        start(thread::Builder::new(), reader, pretended(heard.clone())).expect("a thread");
    until("the flood is heard", || {
        !heard.lock().unwrap().samples.is_empty()
    });
    drop(playing);
    // The writer goes on until nothing holds the reading end.
    until("the thread ends", || writing.is_finished());
    assert_eq!(heard.lock().unwrap().closed, 1);
}

fn mixer() -> (Arc<Mixer>, Reader) {
    let (read, write): (OwnedFd, OwnedFd) = pipe().expect("a pipe");
    (Mixer::start(write).expect("a thread"), Reader::new(read))
}

/// The samples that come out of the pipe until `frames` frames have.
fn take(reader: &mut Reader, frames: usize) -> Vec<f32> {
    let mut period = silent();
    let mut samples = Vec::new();
    let start = Instant::now();
    while samples.len() < frames * 2 {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "{}",
            samples.len()
        );
        let taken = reader.read(&mut period).expect("the writer is there");
        samples.extend_from_slice(&period[..taken * 2]);
    }
    samples
}

#[test]
fn the_players_are_added_up_and_one_that_is_paused_holds_up_no_other() {
    let (mixer, mut reader) = mixer();
    let (one, two) = (mixer.stream(), mixer.stream());
    // Only one writes: the other holds nothing up.
    one.write(&bytes_of(&[0.25; 200]));
    assert_eq!(take(&mut reader, 100), vec![0.25; 200]);

    // Fill the pipe, so that what both write next is mixed together.
    let filler = mixer.stream();
    let filling = thread::spawn(move || {
        for _ in 0..12 {
            filler.write(&bytes_of(&[0.0; 2 * PERIOD_FRAMES]));
        }
    });
    until("the pipe fills", || one.delay() > 8000);
    one.write(&bytes_of(&[0.25; 200]));
    two.write(&bytes_of(&[0.5; 200]));
    let mut samples = Vec::new();
    until("both are heard together", || {
        samples.extend(take(&mut reader, 1));
        samples.contains(&0.75)
    });
    filling.join().unwrap();
}

#[test]
fn a_player_waits_at_the_pace_of_the_pipe_until_it_is_flushed() {
    let (mixer, mut reader) = mixer();
    let stream = Arc::new(mixer.stream());
    let writes = Arc::new(AtomicU64::new(0));
    let (writing, counted, stop) = (
        stream.clone(),
        writes.clone(),
        Arc::new(AtomicBool::new(false)),
    );
    let stopping = stop.clone();
    let thread = thread::spawn(move || {
        while !stopping.load(Ordering::SeqCst) {
            writing.write(&bytes_of(&[0.5; 2 * PERIOD_FRAMES]));
            counted.fetch_add(1, Ordering::SeqCst);
        }
    });
    thread::sleep(Duration::from_millis(300));
    let stuck = writes.load(Ordering::SeqCst);
    // The pipe (64 KiB, 8 periods), the period that the mixer holds and the queue.
    assert!((8..=14).contains(&stuck), "{stuck} periods were taken");
    // What is on its way is what was written and not taken.
    let delay = u64::from(stream.delay());
    let held = stuck * PERIOD_FRAMES as u64;
    assert!(
        delay + 512 >= held && delay <= held + 512,
        "{delay} of {held}"
    );
    take(&mut reader, 4 * PERIOD_FRAMES);
    until("reading lets it go on", || {
        writes.load(Ordering::SeqCst) >= stuck + 3
    });
    thread::sleep(Duration::from_millis(100));
    let stuck = writes.load(Ordering::SeqCst);
    let waiting = stream.delay();
    stop.store(true, Ordering::SeqCst);
    stream.flush();
    until("a flush ends a write that waits", || thread.is_finished());
    assert_eq!(writes.load(Ordering::SeqCst), stuck + 1);
    // The two periods of the queue are gone, and what that write held is not put in their place.
    assert_eq!(stream.delay(), waiting - 2 * PERIOD_FRAMES as u32);
}

/// The offset between picture and sound with a device that has 200 ms of latency. The media
/// process's clock is what it wrote less what [`preck_media::sound::Stream::delay`] says; the
/// device holds what it was given for 200 ms more. So a sample is heard that much after the clock
/// (and with it the picture) has passed it. Measured here, not reached: nothing tells the media
/// process the device's latency.
#[test]
fn the_offset_with_a_device_of_200_ms_latency() {
    const LATENCY: Duration = Duration::from_millis(200);
    /// Holds each period for [`LATENCY`] before it is heard.
    struct Late {
        due: Instant,
        held: VecDeque<(Instant, bool)>,
        heard_at: Arc<Mutex<Option<Instant>>>,
    }
    impl Device for Late {
        fn wait(&mut self) -> Result<(), String> {
            thread::sleep(self.due.saturating_duration_since(Instant::now()));
            self.due += PERIOD;
            Ok(())
        }
        fn play(&mut self, period: &Period) -> Result<(), String> {
            let now = Instant::now();
            let marked = period.contains(&1.0);
            self.held.push_back((now + LATENCY, marked));
            while self.held.front().is_some_and(|(at, _)| *at <= now) {
                let (at, marked) = self.held.pop_front().unwrap();
                if marked {
                    self.heard_at.lock().unwrap().get_or_insert(at);
                }
            }
            Ok(())
        }
    }

    let (mixer, reader) = mixer();
    let heard_at = Arc::new(Mutex::new(None));
    let given = heard_at.clone();
    thread::spawn(move || {
        play(reader, move || {
            Ok(Box::new(Late {
                due: Instant::now(),
                held: Default::default(),
                heard_at: given.clone(),
            }) as Box<dyn Device>)
        })
    });

    let stream = mixer.stream();
    const MARK: u64 = 50;
    let mut written = 0u64;
    let mut passed_at = None;
    let start = Instant::now();
    while heard_at.lock().unwrap().is_none() {
        assert!(start.elapsed() < Duration::from_secs(10));
        let value = if written == MARK { 1.0 } else { 0.0 };
        stream.write(&bytes_of(&[value; 2 * PERIOD_FRAMES]));
        written += 1;
        let clock = (written * PERIOD_FRAMES as u64).saturating_sub(u64::from(stream.delay()));
        if passed_at.is_none() && clock > MARK * PERIOD_FRAMES as u64 {
            passed_at = Some(Instant::now());
        }
    }
    let heard_at = heard_at.lock().unwrap().unwrap();
    let offset = heard_at.saturating_duration_since(passed_at.expect("the clock passed the mark"));
    let _ = writeln!(
        std::io::stderr(),
        "with a device of 200 ms latency the sound is {offset:?} behind the clock"
    );
    assert!(
        offset > Duration::from_millis(150) && offset < Duration::from_millis(300),
        "{offset:?}"
    );
}
