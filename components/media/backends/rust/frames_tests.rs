// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Players of coded frames, driven as a `MediaSource` drives them.

use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use servo_base::generic_channel::GenericCallback;
use servo_media_player::{
    CodedFrame, FrameChange, FrameCodec, Player, PlayerError, PlayerEvent, StreamType, TrackConfig,
};

use crate::player::{Options, Output, RustPlayer};
use crate::sound::{CHANNELS, RATE};

/// Takes the sound ten times as fast as a device, and counts it.
struct Count(Arc<Mutex<usize>>);

impl Output for Count {
    fn write(&mut self, frames: &[f32]) {
        *self.0.lock().unwrap() += frames.len() / CHANNELS;
        thread::sleep(Duration::from_millis(1));
    }
}

/// An `OpusHead` of one channel.
fn head() -> Vec<u8> {
    let mut head = b"OpusHead\x01\x01".to_vec();
    head.extend(0u16.to_le_bytes());
    head.extend(RATE.to_le_bytes());
    head.extend([0; 3]);
    head
}

fn config() -> TrackConfig {
    TrackConfig {
        codec: FrameCodec::Opus,
        codec_data: head(),
    }
}

/// Packets of 20 ms of silence, each numbered by its place.
fn silence(packets: std::ops::Range<u64>) -> Vec<CodedFrame> {
    packets
        .map(|number| CodedFrame {
            number,
            time: number as f64 * 0.02,
            duration: 0.02,
            key: true,
            data: vec![0xf8, 0xff, 0xfe],
        })
        .collect()
}

fn events() -> (GenericCallback<PlayerEvent>, Receiver<PlayerEvent>) {
    let (sender, events) = mpsc::channel();
    let callback = GenericCallback::new(move |event| {
        // The test may be over.
        let _ = sender.send(event.expect("an event"));
    })
    .unwrap();
    (callback, events)
}

struct Source {
    player: RustPlayer,
    events: Receiver<PlayerEvent>,
    heard: Arc<Mutex<usize>>,
}

impl Source {
    /// A player of one second with its track, told to play.
    fn new() -> Self {
        let (callback, events) = events();
        let heard = Arc::new(Mutex::new(0));
        let player = RustPlayer::new(
            StreamType::Frames,
            callback,
            Box::new(Count(heard.clone())),
            Options::default(),
        );
        player.set_duration(Some(1.));
        player.add_track(7, config()).unwrap();
        player.play().unwrap();
        Self {
            player,
            events,
            heard,
        }
    }

    fn until(&self, wanted: impl Fn(&PlayerEvent) -> bool) -> Vec<PlayerEvent> {
        let mut seen = Vec::new();
        loop {
            let event = self
                .events
                .recv_timeout(Duration::from_secs(10))
                .unwrap_or_else(|_| panic!("nothing more after {seen:?}"));
            let done = wanted(&event);
            seen.push(event);
            if done {
                return seen;
            }
        }
    }

    fn to_the_end(&self) -> Vec<PlayerEvent> {
        self.until(|event| matches!(event, PlayerEvent::EndOfStream))
    }

    /// Nothing ends the stream for a while.
    fn does_not_end(&self) {
        let until = Instant::now() + Duration::from_millis(500);
        while let Ok(event) = self
            .events
            .recv_timeout(until.saturating_duration_since(Instant::now()))
        {
            assert!(!matches!(event, PlayerEvent::EndOfStream), "{event:?}");
        }
    }

    fn seconds_heard(&self) -> f64 {
        *self.heard.lock().unwrap() as f64 / f64::from(RATE)
    }

    #[track_caller]
    fn heard_about(&self, seconds: f64) {
        let heard = self.seconds_heard();
        assert!((heard - seconds).abs() < 0.005, "{heard} s, not {seconds}");
    }
}

#[test]
fn appended_frames_play_to_the_end() {
    let source = Source::new();
    let events = source.until(|event| matches!(event, PlayerEvent::MetadataUpdated(_)));
    let Some(PlayerEvent::MetadataUpdated(metadata)) = events.last() else {
        unreachable!()
    };
    assert_eq!(metadata.duration, Some(Duration::from_secs(1)));
    source.player.append_frames(7, silence(0..50));
    source.player.end_of_stream().unwrap();
    let events = source.to_the_end();
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, PlayerEvent::DurationChanged(_))),
        "{events:?}"
    );
    source.heard_about(1.);
    assert_eq!(source.player.clock().now(), 1.);
}

#[test]
fn the_player_waits_at_a_hole() {
    let source = Source::new();
    source.player.append_frames(7, silence(0..25));
    source.player.append_frames(7, silence(35..50));
    source.player.end_of_stream().unwrap();
    source.does_not_end();
    source.heard_about(0.5);
    // Appending opens the stream again: it does not end until it is ended again.
    source.player.append_frames(7, silence(25..35));
    source.does_not_end();
    source.heard_about(1.);
    source.player.end_of_stream().unwrap();
    source.to_the_end();
}

#[test]
fn removed_frames_are_not_played_and_cut_ones_end_sooner() {
    let source = Source::new();
    source.player.pause().unwrap();
    // Said before the frames are there, so that none is decoded first.
    source.player.seek(0.).unwrap();
    source.player.append_frames(7, silence(0..1));
    source.player.change_frames(7, &[FrameChange::Removed(0)]);
    let mut frames = silence(0..25);
    frames.iter_mut().for_each(|frame| frame.number += 100);
    source.player.append_frames(7, frames);
    // The last frame goes, and the one before it ends sooner.
    source.player.change_frames(
        7,
        &[FrameChange::Removed(124), FrameChange::Cut(123, 0.01)],
    );
    source.player.set_duration(Some(0.47));
    source.player.end_of_stream().unwrap();
    source.player.seek(0.).unwrap();
    source.player.play().unwrap();
    source.to_the_end();
    source.heard_about(0.47);
}

#[test]
fn a_seek_begins_at_its_place() {
    let source = Source::new();
    source.player.pause().unwrap();
    source.player.append_frames(7, silence(0..50));
    source.player.end_of_stream().unwrap();
    source.player.seek(0.81).unwrap();
    source.until(|event| matches!(event, PlayerEvent::SeekDone(to) if *to == 0.81));
    source.player.play().unwrap();
    source.to_the_end();
    source.heard_about(0.19);
}

#[test]
fn a_seek_to_where_nothing_is_waits_for_the_frames() {
    let source = Source::new();
    source.player.append_frames(7, silence(0..10));
    source.player.seek(0.8).unwrap();
    source.does_not_end();
    source.player.append_frames(7, silence(36..50));
    source.until(|event| matches!(event, PlayerEvent::SeekDone(to) if *to == 0.8));
    source.player.end_of_stream().unwrap();
    source.to_the_end();
}

#[test]
fn one_track_is_played() {
    let source = Source::new();
    assert_eq!(
        source.player.add_track(8, config()),
        Err(PlayerError::SetTrackFailed)
    );
    let bad = TrackConfig {
        codec: FrameCodec::Opus,
        codec_data: b"OpusHead".to_vec(),
    };
    assert!(source.player.add_track(7, bad).is_err());
    let mut long = head();
    long.resize(21 + 256, 0);
    let long = TrackConfig {
        codec: FrameCodec::Opus,
        codec_data: long,
    };
    assert!(source.player.add_track(7, long).is_err());
    // Frames of another track are passed over.
    source.player.append_frames(8, silence(0..50));
    source.player.end_of_stream().unwrap();
    source.to_the_end();
    source.heard_about(0.);
}

#[test]
fn a_removed_track_makes_room_for_another() {
    let source = Source::new();
    source.player.pause().unwrap();
    source.player.append_frames(7, silence(0..50));
    source.player.remove_track(7);
    source.player.add_track(8, config()).unwrap();
    source.player.append_frames(8, silence(0..25));
    source.player.end_of_stream().unwrap();
    source.player.seek(0.).unwrap();
    source.player.play().unwrap();
    source.to_the_end();
    source.heard_about(0.5);
}

#[test]
fn a_duration_that_cannot_be_held_is_none() {
    let (callback, events) = events();
    let player = RustPlayer::new(
        StreamType::Frames,
        callback,
        Box::new(Count(Arc::default())),
        Options::default(),
    );
    player.set_duration(Some(1e300));
    player.add_track(7, config()).unwrap();
    let event = events.recv_timeout(Duration::from_secs(10)).unwrap();
    assert!(
        matches!(&event, PlayerEvent::MetadataUpdated(metadata) if metadata.duration.is_none()),
        "{event:?}"
    );
}
