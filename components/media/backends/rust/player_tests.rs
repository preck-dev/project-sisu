// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The players, driven as a media element drives them.

use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use servo_base::generic_channel::{self, GenericCallback};
use servo_media::Backend;
use servo_media_player::{Player, PlayerError, PlayerEvent, StreamType};
use servo_media_traits::{ClientContextId, MediaInstance};

use super::{Options, Output, Pace, RustPlayer};
use crate::RustBackend;
use crate::sound::{CHANNELS, RATE};

const MP3: &[u8] = include_bytes!("../../../../tests/wpt/tests/media/sound_5.mp3");
const VORBIS: &[u8] = include_bytes!("../../../../tests/wpt/tests/media/sound_5.oga");
const FLAC: &[u8] = include_bytes!("../../../../tests/wpt/tests/webcodecs/sfx.flac");

/// A WAV file of 16-bit mono sound at 48,000 a second, one level for each second.
fn wav(levels: &[i16]) -> Vec<u8> {
    let samples: Vec<u8> = levels
        .iter()
        .flat_map(|level| std::iter::repeat_n(level.to_le_bytes(), RATE as usize))
        .flatten()
        .collect();
    let mut file = b"RIFF".to_vec();
    file.extend((36 + samples.len() as u32).to_le_bytes());
    file.extend(b"WAVEfmt ");
    file.extend(16u32.to_le_bytes());
    file.extend(1u16.to_le_bytes());
    file.extend(1u16.to_le_bytes());
    file.extend(RATE.to_le_bytes());
    file.extend((RATE * 2).to_le_bytes());
    file.extend(2u16.to_le_bytes());
    file.extend(16u16.to_le_bytes());
    file.extend(b"data");
    file.extend((samples.len() as u32).to_le_bytes());
    file.extend(samples);
    file
}

fn ogg_page(flags: u8, granule: u64, sequence: u32, packet: &[u8]) -> Vec<u8> {
    let mut page = b"OggS\0".to_vec();
    page.push(flags);
    page.extend(granule.to_le_bytes());
    page.extend(7u32.to_le_bytes());
    page.extend(sequence.to_le_bytes());
    page.extend([0; 4]);
    assert!(packet.len() < 255);
    page.extend([1, packet.len() as u8]);
    page.extend(packet);
    let mut crc = 0u32;
    for byte in &page {
        crc ^= u32::from(*byte) << 24;
        for _ in 0..8 {
            crc = (crc << 1) ^
                if crc & 0x8000_0000 != 0 {
                    0x04c1_1db7
                } else {
                    0
                };
        }
    }
    page[22..26].copy_from_slice(&crc.to_le_bytes());
    page
}

const SKIP: u16 = 312;

/// The two header pages of Opus in Ogg.
fn opus_head() -> Vec<u8> {
    let mut head = b"OpusHead\x01\x01".to_vec();
    head.extend(SKIP.to_le_bytes());
    head.extend(RATE.to_le_bytes());
    head.extend([0; 3]);
    let mut file = ogg_page(2, 0, 0, &head);
    file.extend(ogg_page(0, 0, 1, b"OpusTags\0\0\0\0\0\0\0\0"));
    file
}

/// One second of silence as Opus in Ogg.
fn opus() -> Vec<u8> {
    let mut file = opus_head();
    // Each packet is 20 ms.
    for packet in 1..=51u64 {
        let last = packet == 51;
        let granule = (packet * 960).min(u64::from(RATE) + u64::from(SKIP));
        file.extend(ogg_page(
            if last { 4 } else { 0 },
            granule,
            1 + packet as u32,
            &[0xf8, 0xff, 0xfe],
        ));
    }
    file
}

/// Takes the sound ten times as fast as a device, and keeps it.
struct Capture(Arc<Mutex<Vec<f32>>>);

impl Output for Capture {
    fn write(&mut self, frames: &[f32]) {
        self.0.lock().unwrap().extend_from_slice(frames);
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// A callback that never waits, as the one of a media element, and what it was told.
fn events_of_a_player() -> (GenericCallback<PlayerEvent>, Receiver<PlayerEvent>) {
    let (sender, receiver) = mpsc::channel();
    let callback = GenericCallback::new(move |event| {
        // The test may be over.
        let _ = sender.send(event.expect("an event"));
    })
    .unwrap();
    (callback, receiver)
}

/// What a media element and its fetch do.
struct Element {
    player: RustPlayer,
    events: Receiver<PlayerEvent>,
    heard: Arc<Mutex<Vec<f32>>>,
    file: Vec<u8>,
    /// How much of the file the server has sent so far.
    served: usize,
    /// The server says that the file ends after what it served.
    finished: bool,
    next: usize,
    asked: Vec<u64>,
}

impl Element {
    fn new(file: Vec<u8>) -> Self {
        Self::with(file, Options::default())
    }

    fn with(file: Vec<u8>, options: Options) -> Self {
        let heard = Arc::new(Mutex::new(Vec::new()));
        let mut element = Self::with_output(file, options, Box::new(Capture(heard.clone())));
        element.heard = heard;
        element
    }

    fn with_output(file: Vec<u8>, options: Options, output: Box<dyn Output>) -> Self {
        let (callback, events) = events_of_a_player();
        let player = RustPlayer::new(StreamType::Seekable, callback, output, options);
        player.set_seekable(true).unwrap();
        player.set_input_size(file.len() as u64).unwrap();
        let served = file.len();
        Self {
            player,
            events,
            heard: Arc::default(),
            file,
            served,
            finished: true,
            next: 0,
            asked: Vec::new(),
        }
    }

    fn feed(&mut self) {
        while self.next < self.served {
            let end = (self.next + 4096).min(self.served);
            match self.player.push_data(self.file[self.next..end].to_vec()) {
                Ok(()) => self.next = end,
                Err(PlayerError::EnoughData) => return,
                Err(error) => panic!("{error:?}"),
            }
        }
        if self.finished {
            self.player.end_of_stream().unwrap();
        }
    }

    /// Handles events until one matches, and returns those that came.
    fn until(&mut self, wanted: impl Fn(&PlayerEvent) -> bool) -> Vec<PlayerEvent> {
        let mut seen = Vec::new();
        let started = std::time::Instant::now();
        loop {
            let event = self
                .events
                .recv_timeout(Duration::from_secs(20))
                .unwrap_or_else(|_| panic!("nothing more after {seen:?}"));
            let done = wanted(&event);
            match event {
                PlayerEvent::NeedData => self.feed(),
                PlayerEvent::SeekData(offset, ref lock) => {
                    self.asked.push(offset);
                    let (sender, receiver) = generic_channel::channel::<()>().unwrap();
                    lock.lock_channel.send((true, sender)).unwrap();
                    receiver.recv().unwrap();
                    self.next = offset as usize;
                },
                PlayerEvent::Error(ref why) if !done => panic!("{why}"),
                _ => {},
            }
            seen.push(event);
            assert!(
                started.elapsed() < Duration::from_secs(60),
                "not found, the last: {:?}",
                &seen[seen.len().saturating_sub(20)..]
            );
            if done {
                return seen;
            }
        }
    }

    fn metadata(&mut self) -> Option<f64> {
        let events = self.until(|event| matches!(event, PlayerEvent::MetadataUpdated(_)));
        let Some(PlayerEvent::MetadataUpdated(metadata)) = events.last() else {
            unreachable!()
        };
        metadata.duration.map(|duration| duration.as_secs_f64())
    }

    fn play_to_the_end(&mut self) -> Vec<PlayerEvent> {
        self.until(|event| matches!(event, PlayerEvent::EndOfStream))
    }

    fn seconds_heard(&self) -> f64 {
        (self.heard.lock().unwrap().len() / CHANNELS) as f64 / f64::from(RATE)
    }

    fn error(&mut self) -> String {
        let events = self.until(|event| matches!(event, PlayerEvent::Error(_)));
        let Some(PlayerEvent::Error(why)) = events.last() else {
            unreachable!()
        };
        why.clone()
    }
}

fn last_position(events: &[PlayerEvent]) -> f64 {
    events
        .iter()
        .rev()
        .find_map(|event| match event {
            PlayerEvent::PositionChanged(position) => Some(*position),
            _ => None,
        })
        .expect("a position")
}

#[test]
fn each_format_plays_to_its_end() {
    for (name, file) in [
        ("wav", wav(&[1000])),
        ("mp3", MP3.to_vec()),
        ("vorbis", VORBIS.to_vec()),
        ("flac", FLAC.to_vec()),
        ("opus", opus()),
    ] {
        let mut element = Element::new(file);
        let length = element.metadata().expect(name);
        element.player.play().unwrap();
        let events = element.play_to_the_end();
        let end = last_position(&events);
        // The length that was said last is where it ends.
        let said = events
            .iter()
            .rev()
            .find_map(|event| match event {
                PlayerEvent::DurationChanged(Some(length)) => Some(length.as_secs_f64()),
                _ => None,
            })
            .unwrap_or(length);
        assert!((end - said).abs() < 0.001, "{name}: {end} of {said}");
        let heard = element.seconds_heard();
        assert!((heard - end).abs() < 0.1, "{name}: {heard} s of {end} s");
        assert!(
            (length - end).abs() < 0.2,
            "{name}: said {length}, was {end}"
        );
        assert_eq!(element.player.buffered(), vec![0.0..said], "{name}");
        assert_eq!(element.player.seekable(), vec![0.0..said], "{name}");
        assert_eq!(element.player.clock().now(), end, "{name}");
    }
}

#[test]
fn volume_and_mute_change_the_level() {
    for (volume, muted, context, level) in [
        (1., false, false, 0.25),
        (0.5, false, false, 0.125),
        (1., true, false, 0.),
        (1., false, true, 0.),
    ] {
        let mut element = Element::new(wav(&[8192]));
        element.metadata();
        element.player.set_volume(volume).unwrap();
        element.player.set_mute(muted).unwrap();
        element.player.mute(context).unwrap();
        element.player.play().unwrap();
        element.play_to_the_end();
        let heard = element.heard.lock().unwrap();
        assert_eq!(heard.len(), RATE as usize * CHANNELS);
        assert!(heard.iter().all(|sample| (sample - level).abs() < 1e-4));
    }
}

#[test]
fn a_track_that_is_off_is_not_heard() {
    let mut element = Element::new(wav(&[8192]));
    element.metadata();
    element.player.set_audio_track(0, false).unwrap();
    element.player.play().unwrap();
    element.play_to_the_end();
    assert!(
        element
            .heard
            .lock()
            .unwrap()
            .iter()
            .all(|sample| *sample == 0.)
    );
}

#[test]
fn twice_the_speed_takes_half_the_time() {
    let mut element = Element::new(wav(&[1, 2]));
    element.metadata();
    element.player.set_playback_rate(2.).unwrap();
    element.player.play().unwrap();
    let events = element.play_to_the_end();
    assert_eq!(last_position(&events), 2.);
    assert!((element.seconds_heard() - 1.).abs() < 0.02);
    assert!(element.player.set_playback_rate(-1.).is_err());
}

#[test]
fn nothing_is_heard_while_paused_or_suspended() {
    let mut element = Element::new(wav(&[1, 1, 1, 1]));
    element.metadata();
    assert!(element.player.paused());
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(element.seconds_heard(), 0.);
    element.player.play().unwrap();
    assert!(!element.player.paused());
    element.until(|event| matches!(event, PlayerEvent::PositionChanged(_)));
    for suspend in [false, true] {
        if suspend {
            element.player.suspend().unwrap();
        } else {
            element.player.pause().unwrap();
        }
        // A block that was on its way may still arrive.
        std::thread::sleep(Duration::from_millis(50));
        let heard = element.seconds_heard();
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(element.seconds_heard(), heard);
        element.player.resume().unwrap();
        element.player.play().unwrap();
    }
    element.play_to_the_end();
    assert!((element.seconds_heard() - 4.).abs() < 0.001);
}

#[test]
fn a_seek_goes_on_from_there_and_a_loop_plays_again() {
    let mut element = Element::new(wav(&[3277, 6554, 9830]));
    element.metadata();
    element.player.seek(2.).unwrap();
    element.until(|event| matches!(event, PlayerEvent::SeekDone(to) if *to == 2.));
    element.player.play().unwrap();
    element.play_to_the_end();
    assert!((element.seconds_heard() - 1.).abs() < 0.001);
    assert!((element.heard.lock().unwrap()[0] - 0.3).abs() < 1e-3);

    // A looping element seeks to the start and does not say `play` again.
    element.heard.lock().unwrap().clear();
    element.player.seek(0.).unwrap();
    element.play_to_the_end();
    assert!((element.seconds_heard() - 3.).abs() < 0.001);
    assert!((element.heard.lock().unwrap()[0] - 0.1).abs() < 1e-3);

    // Past the end there is nothing to play.
    element.heard.lock().unwrap().clear();
    element.player.seek(10.).unwrap();
    let events = element.play_to_the_end();
    assert!(
        events
            .iter()
            .any(|event| matches!(event, PlayerEvent::SeekDone(_)))
    );
    assert_eq!(last_position(&events), 3.);
    assert_eq!(element.seconds_heard(), 0.);
}

/// Three seconds of a tone, made by FFmpeg. The WebM files have a picture too, which puts the
/// first cue of the Vorbis one at 3 ms.
const WEBM_VORBIS: &[u8] = include_bytes!("testdata/vorbis.webm");
/// The same with the cues before the sound, where a reader sees them.
const WEBM_CUES_FIRST: &[u8] = include_bytes!("testdata/cues-first.webm");
const WEBM_OPUS: &[u8] = include_bytes!("testdata/opus.webm");
/// Written as a live stream: no cues and no length.
const WEBM_LIVE: &[u8] = include_bytes!("testdata/live.webm");
const MP4_OPUS: &[u8] = include_bytes!("testdata/opus.mp4");

/// One file of each format, with the length of one that does not give it.
fn formats() -> [(&'static str, Vec<u8>, Option<f64>); 10] {
    [
        ("wav", wav(&[1000, 2000, 3000]), None),
        ("mp3", MP3.to_vec(), None),
        ("vorbis", VORBIS.to_vec(), None),
        ("flac", FLAC.to_vec(), None),
        ("opus", opus(), None),
        ("webm vorbis", WEBM_VORBIS.to_vec(), None),
        ("webm cues first", WEBM_CUES_FIRST.to_vec(), None),
        ("webm opus", WEBM_OPUS.to_vec(), None),
        ("webm without cues", WEBM_LIVE.to_vec(), Some(3.)),
        ("mp4 opus", MP4_OPUS.to_vec(), None),
    ]
}

fn seek_done(element: &mut Element, to: f64) {
    element.player.seek(to).unwrap();
    element.until(|event| matches!(event, PlayerEvent::SeekDone(at) if *at == to));
}

#[test]
fn each_format_seeks_to_the_middle() {
    for (name, file, given) in formats() {
        let mut element = Element::new(file);
        let length = element.metadata().or(given).expect(name);
        seek_done(&mut element, length / 2.);
        element.player.play().unwrap();
        element.play_to_the_end();
        let heard = element.seconds_heard();
        assert!(
            (heard - length / 2.).abs() < 0.06,
            "{name}: {heard} of {length}"
        );
    }
}

#[test]
fn each_format_seeks_to_its_end_and_back() {
    for (name, file, given) in formats() {
        for before in [0., 0.001, 0.01] {
            let mut element = Element::new(file.clone());
            let length = element.metadata().or(given).expect(name);
            seek_done(&mut element, length - before);
            element.player.play().unwrap();
            element.play_to_the_end();
            element.heard.lock().unwrap().clear();
            seek_done(&mut element, 0.);
            element.play_to_the_end();
            let heard = element.seconds_heard();
            assert!((heard - length).abs() < 0.06, "{name}: {heard} of {length}");
        }
    }
}

/// A server without ranges, and a file that is opened before all of it is there.
#[test]
fn each_format_loops_without_ranges() {
    for (name, file, _) in formats() {
        let mut element = Element::new(file);
        element.player.set_seekable(false).unwrap();
        element.served = element.file.len() * 3 / 4;
        element.finished = false;
        element.metadata();
        element.player.play().unwrap();
        element.served = element.file.len();
        element.finished = true;
        element.feed();
        element.play_to_the_end();
        let first = element.seconds_heard();
        element.heard.lock().unwrap().clear();
        element.player.seek(0.).unwrap();
        element.play_to_the_end();
        let second = element.seconds_heard();
        assert!(
            (first - second).abs() < 0.05,
            "{name}: {first}, then {second}"
        );
    }
}

/// Without ranges, the last bytes of an Ogg file come after a seek has opened it again and
/// before it seeks.
#[test]
fn a_file_that_is_complete_just_before_a_seek_is_opened_once_more() {
    let (reached, at_the_seek) = mpsc::channel();
    let (go, released) = mpsc::channel::<()>();
    let mut first = true;
    let mut element = Element::with(
        VORBIS.to_vec(),
        Options {
            opened_again: Some(Box::new(move || {
                if std::mem::take(&mut first) {
                    reached.send(()).unwrap();
                    released.recv().unwrap();
                }
            })),
            ..Default::default()
        },
    );
    element.player.set_seekable(false).unwrap();
    element.served = element.file.len() * 3 / 4;
    element.finished = false;
    element.metadata();
    element.player.play().unwrap();
    element.until(|event| matches!(event, PlayerEvent::PositionChanged(_)));
    element.player.seek(0.).unwrap();
    at_the_seek
        .recv_timeout(Duration::from_secs(20))
        .expect("the file is opened again");
    element.served = element.file.len();
    element.finished = true;
    element.feed();
    go.send(()).unwrap();
    element.play_to_the_end();
}

/// Without ranges, and with a start that has left the window, the source cannot seek: the
/// element is asked for the file from its start. The Opus file is smaller than the window.
#[test]
fn each_format_goes_back_to_a_start_that_is_no_longer_held() {
    for (name, file, given) in formats() {
        // Without ranges an Ogg file that is not all held does not say how long it is.
        let length = Element::new(file.clone()).metadata().or(given).expect(name);
        let mut element = Element::with(
            file,
            Options {
                held_limit: 8 * 1024,
                ..Default::default()
            },
        );
        element.player.set_seekable(false).unwrap();
        element.metadata();
        element.player.play().unwrap();
        element.play_to_the_end();
        element.heard.lock().unwrap().clear();
        element.player.seek(0.).unwrap();
        element.play_to_the_end();
        let heard = element.seconds_heard();
        assert!((heard - length).abs() < 0.06, "{name}: {heard} of {length}");
    }
}

#[test]
fn a_seek_past_where_a_file_breaks_off_ends_it() {
    for (name, file, given) in formats() {
        // A cut Ogg file does not say how long it was.
        let length = Element::new(file.clone()).metadata().or(given).expect(name);
        let mut element = Element::new(file);
        // Three quarters: the first half of the FLAC file ends before its first sound.
        element.served = element.file.len() * 3 / 4;
        element.metadata();
        seek_done(&mut element, length * 0.9);
        element.player.play().unwrap();
        element.play_to_the_end();
    }
}

#[test]
fn two_seconds_of_sound_are_held_ahead() {
    let mut element = Element::new(wav(&[1; 6]));
    element.metadata();
    let queued = || element.player.shared.lock().queued;
    let started = std::time::Instant::now();
    while queued() < 2 * RATE as usize {
        assert!(started.elapsed() < Duration::from_secs(20), "{}", queued());
        std::thread::sleep(Duration::from_millis(1));
    }
    std::thread::sleep(Duration::from_millis(100));
    // One packet more at the most.
    assert!(queued() < 5 * RATE as usize / 2, "{}", queued());
}

#[test]
fn a_file_that_is_still_loading_plays_as_far_as_it_is() {
    let mut element = Element::new(wav(&[1, 1]));
    element.served = element.file.len() / 2;
    element.finished = false;
    element.metadata();
    element.player.play().unwrap();
    element
        .until(|event| matches!(event, PlayerEvent::PositionChanged(position) if *position >= 0.9));
    let buffered = element.player.buffered();
    assert!((buffered[0].end - 1.).abs() < 0.01, "{buffered:?}");
    assert!(element.seconds_heard() < 1.01);

    element.served = element.file.len();
    element.finished = true;
    element.feed();
    element.play_to_the_end();
    assert!((element.seconds_heard() - 2.).abs() < 0.001);
}

#[test]
fn a_file_that_breaks_off_ends_where_it_broke() {
    let mut element = Element::new(wav(&[1, 1]));
    element.served = 44 + RATE as usize * 2;
    element.metadata();
    element.player.play().unwrap();
    let events = element.play_to_the_end();
    assert!((last_position(&events) - 1.).abs() < 0.001);
    assert!(
        events
            .iter()
            .any(|event| matches!(event, PlayerEvent::DurationChanged(Some(_))))
    );
}

#[test]
fn a_full_player_asks_for_the_rest_when_it_needs_it() {
    let mut element = Element::with(
        wav(&[1, 1, 1, 1]),
        Options {
            held_limit: 64 * 1024,
            ..Default::default()
        },
    );
    element.metadata();
    assert!(element.player.shared.bytes.held() <= 64 * 1024);
    element.player.play().unwrap();
    element.play_to_the_end();
    assert!((element.seconds_heard() - 4.).abs() < 0.001);
    assert!(!element.asked.is_empty());
    assert!(element.asked.is_sorted(), "{:?}", element.asked);

    // The start has left the window: it is asked for again.
    element.heard.lock().unwrap().clear();
    element.player.seek(0.).unwrap();
    element.play_to_the_end();
    assert!((element.seconds_heard() - 4.).abs() < 0.001);
}

#[test]
fn an_mp3_with_a_large_cover_plays() {
    let cover = 2 * 1024 * 1024u32;
    let mut file = b"ID3\x04\0\0".to_vec();
    file.extend(
        (0..4)
            .rev()
            .map(|part| ((cover >> (7 * part)) & 0x7f) as u8),
    );
    file.resize(file.len() + cover as usize, 0xff);
    file.extend(MP3);
    let mut element = Element::new(file);
    element.metadata();
    element.player.play().unwrap();
    element.play_to_the_end();
    assert!(element.seconds_heard() > 1.);
}

#[test]
fn what_is_no_sound_is_an_error() {
    for file in [
        b"<!doctype html>".to_vec(),
        Vec::new(),
        vec![0; 2 * 1024 * 1024],
    ] {
        let mut element = Element::new(file);
        element.error();
    }
}

#[test]
fn a_decoder_that_panics_ends_its_player_only() {
    let mut element = Element::with(
        wav(&[1]),
        Options {
            panic_in_decoder: true,
            ..Default::default()
        },
    );
    assert_eq!(element.error(), "the decoder panicked");
    // The element goes on talking to it.
    element.player.play().unwrap();
    element.player.push_data(vec![0; 16]).unwrap();
    assert!(element.player.buffered().is_empty() || element.player.stop().is_ok());
}

#[test]
fn a_media_stream_is_an_error() {
    let (callback, events) = events_of_a_player();
    let _player = RustPlayer::new(
        StreamType::Stream,
        callback,
        Box::new(Capture(Default::default())),
        Options::default(),
    );
    assert!(matches!(
        events.recv_timeout(Duration::from_secs(5)),
        Ok(PlayerEvent::Error(_))
    ));
}

#[test]
fn a_context_is_muted_and_suspended_with_its_players() {
    let backend = RustBackend::default();
    let id = ClientContextId::build(1, 1);
    // Put in the context by hand, so that a player is told only what is called below.
    let player_in_context = || {
        let mut element = Element::new(wav(&[8192]));
        element.metadata();
        backend
            .contexts()
            .players
            .entry(id)
            .or_default()
            .push(element.player.control());
        element
    };

    let mut element = player_in_context();
    backend.suspend(&id);
    element.player.play().unwrap();
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(element.seconds_heard(), 0.);
    backend.resume(&id);
    element.play_to_the_end();
    assert_eq!(element.seconds_heard(), 1.);

    // Nothing is told after the mute, so it is silent only if the mute was told.
    let mut element = player_in_context();
    backend.mute(&id, true);
    element.player.play().unwrap();
    element.play_to_the_end();
    assert_eq!(element.seconds_heard(), 1.);
    assert!(
        element
            .heard
            .lock()
            .unwrap()
            .iter()
            .all(|sample| *sample == 0.)
    );

    // A player that is there while its context is muted and unmuted again is heard.
    let mut element = player_in_context();
    backend.mute(&id, true);
    backend.mute(&id, false);
    element.player.play().unwrap();
    element.play_to_the_end();
    assert!(
        element
            .heard
            .lock()
            .unwrap()
            .iter()
            .any(|sample| *sample != 0.)
    );
}

#[test]
fn without_a_device_the_sound_goes_at_the_pace_of_one() {
    let mut pace = Pace::default();
    let block = vec![0.; RATE as usize / 100 * CHANNELS];
    let started = std::time::Instant::now();
    for _ in 0..10 {
        pace.write(&block);
    }
    assert!(started.elapsed() >= Duration::from_millis(100));
}

#[test]
fn a_stream_of_broken_packets_is_given_up() {
    let mut file = opus_head();
    for packet in 1..=150u64 {
        // Code 3 with a count of no frames is no Opus packet.
        file.extend(ogg_page(0, packet * 960, 1 + packet as u32, &[0xfb, 0x00]));
    }
    let mut element = Element::new(file);
    assert_eq!(element.error(), "the resource is broken");
}

#[cfg(feature = "media-video-in-page-process")]
#[path = "video_tests.rs"]
mod video;

/// The gate (docs/design/media-rust.md): in a build without the feature, a file that holds only
/// AV1 pictures is not loaded, also where the element would show them.
#[cfg(not(feature = "media-video-in-page-process"))]
#[test]
fn without_the_feature_no_video_is_loaded() {
    use servo_media_player::video::{VideoFrame, VideoFrameRenderer};

    #[derive(malloc_size_of_derive::MallocSizeOf)]
    struct Screen;

    impl VideoFrameRenderer for Screen {
        fn render(&mut self, _: VideoFrame) {
            panic!("a picture");
        }
    }

    for file in [
        &include_bytes!("testdata/av1.webm")[..],
        &include_bytes!("testdata/av1.mp4")[..],
    ] {
        let options = Options {
            renderer: Some(Arc::new(Mutex::new(Screen))),
            ..Default::default()
        };
        let mut element = Element::with(file.to_vec(), options);
        let events = element.until(|event| {
            matches!(
                event,
                PlayerEvent::Error(_) | PlayerEvent::MetadataUpdated(_)
            )
        });
        assert!(matches!(events.last(), Some(PlayerEvent::Error(_))));
    }
}
