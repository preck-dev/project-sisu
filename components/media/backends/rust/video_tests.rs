// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Players with pictures. The files hold one second of FFmpeg's test picture, 64 by 64, 12
//! pictures a second, a key frame at every fourth; `av1-sound.mp4` has two seconds of sound
//! beside it, `av1-short-sound.mp4` a third of a second. Sound is taken at the pace of a device, which the pictures follow.

use std::io::Cursor;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use malloc_size_of_derive::MallocSizeOf;
use servo_media_av1::Decoder;
use servo_media_player::video::{VideoFrame, VideoFrameRenderer};
use servo_media_player::{Player, PlayerEvent};

use super::{Element, Options, Pace};
use crate::reader::Reader;
use crate::video::to_bgra;

const WEBM: &[u8] = include_bytes!("testdata/av1.webm");
const MP4: &[u8] = include_bytes!("testdata/av1.mp4");
const WITH_SOUND: &[u8] = include_bytes!("testdata/av1-sound.mp4");
const SHORT_SOUND: &[u8] = include_bytes!("testdata/av1-short-sound.mp4");

/// What the element was shown.
#[derive(Clone, Default, MallocSizeOf)]
struct Screen {
    #[ignore_malloc_size_of = "A test"]
    shown: Arc<Mutex<Vec<Arc<Vec<u8>>>>>,
    #[conditional_malloc_size_of]
    hidden: Arc<AtomicBool>,
}

impl VideoFrameRenderer for Screen {
    fn render(&mut self, frame: VideoFrame) {
        assert_eq!((frame.get_width(), frame.get_height()), (64, 64));
        self.shown.lock().unwrap().push(frame.get_data());
    }

    fn is_hidden(&self) -> bool {
        self.hidden.load(Ordering::Relaxed)
    }
}

impl Screen {
    fn count(&self) -> usize {
        self.shown.lock().unwrap().len()
    }

    /// Waits until the picture that is shown is `wanted`.
    fn shows(&self, wanted: &[u8]) {
        let started = Instant::now();
        while self.shown.lock().unwrap().last().map(|frame| &frame[..]) != Some(wanted) {
            assert!(started.elapsed() < Duration::from_secs(20), "not shown");
            thread::sleep(Duration::from_millis(5));
        }
    }
}

/// The twelve pictures as they are to be shown.
fn pictures() -> Vec<Vec<u8>> {
    let mut reader = Reader::open(Box::new(Cursor::new(WEBM.to_vec()))).expect("not opened");
    let mut decoder = Decoder::new().expect("no decoder");
    let mut decoded = Vec::new();
    while let Some(read) = reader.next_packet().expect("not read") {
        decoder
            .decode(&read.packet.data, 0, &mut decoded)
            .expect("not decoded");
    }
    decoder.finish(&mut decoded).expect("not finished");
    let pictures: Vec<_> = decoded
        .iter()
        .map(|picture| to_bgra(picture).expect("no picture"))
        .collect();
    assert_eq!(pictures.len(), 12);
    pictures
}

fn element(file: &[u8], screen: &Screen) -> Element {
    let options = Options {
        renderer: Some(Arc::new(Mutex::new(screen.clone()))),
        ..Default::default()
    };
    Element::with_output(file.to_vec(), options, Box::new(Pace::default()))
}

/// The length, and the numbers of video and audio tracks, of a file of 64 by 64.
fn metadata(element: &mut Element) -> (f64, usize, usize) {
    let events = element.until(|event| matches!(event, PlayerEvent::MetadataUpdated(_)));
    let Some(PlayerEvent::MetadataUpdated(metadata)) = events.last() else {
        unreachable!()
    };
    assert_eq!((metadata.width, metadata.height), (64, 64));
    (
        metadata.duration.expect("a length").as_secs_f64(),
        metadata.video_tracks.len(),
        metadata.audio_tracks.len(),
    )
}

fn seek(element: &mut Element, to: f64) {
    element.player.seek(to).unwrap();
    element.until(|event| matches!(event, PlayerEvent::SeekDone(_)));
}

#[test]
fn av1_plays_to_its_last_picture() {
    let pictures = pictures();
    for (name, file) in [("webm", WEBM), ("mp4", MP4)] {
        let screen = Screen::default();
        let mut element = element(file, &screen);
        let (length, video, audio) = metadata(&mut element);
        assert!((length - 1.).abs() < 0.1, "{name}: {length}");
        assert_eq!((video, audio), (1, 0), "{name}");
        element.player.play().unwrap();
        element.play_to_the_end();
        screen.shows(&pictures[11]);
        // In order, and no more than a few are late.
        let mut next = 0;
        for frame in screen.shown.lock().unwrap().iter() {
            next += 1 + pictures[next..]
                .iter()
                .position(|picture| picture[..] == frame[..])
                .unwrap_or_else(|| panic!("{name}: a picture out of order"));
        }
        assert!(screen.count() >= 8, "{name}: {}", screen.count());
    }
}

#[test]
fn a_paused_player_shows_the_picture_of_its_place() {
    let pictures = pictures();
    for file in [WEBM, MP4] {
        let screen = Screen::default();
        let mut element = element(file, &screen);
        metadata(&mut element);
        screen.shows(&pictures[0]);
        thread::sleep(Duration::from_millis(200));
        assert_eq!(screen.count(), 1);
        // Between key frames, forward and back; and past the end.
        for (to, picture) in [(0.8, 9), (0.3, 3), (5., 11)] {
            seek(&mut element, to);
            screen.shows(&pictures[picture]);
        }
        thread::sleep(Duration::from_millis(200));
        assert_eq!(screen.count(), 4);
    }
}

#[test]
fn a_hidden_player_shows_nothing_until_it_is_seen() {
    let pictures = pictures();
    let screen = Screen::default();
    screen.hidden.store(true, Ordering::Relaxed);
    let mut element = element(WEBM, &screen);
    metadata(&mut element);
    element.player.play().unwrap();
    element.play_to_the_end();
    assert_eq!(screen.count(), 0);
    screen.hidden.store(false, Ordering::Relaxed);
    screen.shows(&pictures[11]);
}

#[test]
fn av1_in_mp4_plays_without_ranges() {
    let pictures = pictures();
    let screen = Screen::default();
    // Its `moov` box is before the data.
    let mut element = element(WITH_SOUND, &screen);
    element.player.set_seekable(false).unwrap();
    // A resource that is all there can be sought in: its end is not said yet.
    element.finished = false;
    assert_eq!(metadata(&mut element).1, 1);
    element.player.end_of_stream().unwrap();
    element.player.play().unwrap();
    element.play_to_the_end();
    screen.shows(&pictures[11]);
}

#[test]
fn pictures_that_are_longer_than_the_sound() {
    let pictures = pictures();
    let screen = Screen::default();
    let mut element = element(SHORT_SOUND, &screen);
    let (length, video, audio) = metadata(&mut element);
    assert!((length - 1.).abs() < 0.1, "{length}");
    assert_eq!((video, audio), (1, 1));
    element.player.play().unwrap();
    element.play_to_the_end();
    screen.shows(&pictures[11]);
    assert!((element.player.clock().now() - 1.).abs() < 0.1);
}

#[test]
fn sound_that_is_longer_than_the_pictures() {
    let pictures = pictures();
    let screen = Screen::default();
    let mut element = element(WITH_SOUND, &screen);
    let (length, video, audio) = metadata(&mut element);
    assert!((length - 2.).abs() < 0.1, "{length}");
    assert_eq!((video, audio), (1, 1));
    // Past the end of the shorter track.
    seek(&mut element, 1.5);
    screen.shows(&pictures[11]);
    element.player.play().unwrap();
    element.play_to_the_end();
    assert!((element.player.clock().now() - 2.).abs() < 0.1);
}
