// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the media process refuses of its content process, and its pool of frames. The test is the
//! content process, and sends what it likes.

mod common;

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use common::*;
use ipc_channel::ipc::{IpcReceiver, IpcSender, IpcSharedMemory};
use preck_media::{
    Event, FromMedia, MAX_PLAYERS, MAX_PUSH, MAX_PUSHES_IN_FLIGHT, MAX_RANGES, MAX_TEXT,
    MAX_TRACKS, Refusals, ToMedia,
};
use servo_media_player::metadata::Metadata;
use servo_media_player::{PlayerEvent, StreamType};

struct Content {
    to_media: IpcSender<ToMedia>,
    from_media: IpcReceiver<FromMedia>,
    world: World,
    refusals: Arc<Refusals>,
}

impl Content {
    fn new() -> Content {
        let (to_media, from_media, world, refusals, _server) = server();
        Content {
            to_media,
            from_media,
            world,
            refusals,
        }
    }

    fn send(&self, message: ToMedia) {
        self.to_media.send(message).unwrap();
    }

    fn create(&self, player: u32) {
        self.send(ToMedia::Create {
            player,
            stream_type: StreamType::Seekable,
            video: true,
        });
    }

    fn receive(&self) -> FromMedia {
        self.from_media.try_recv_timeout(PATIENCE).unwrap()
    }

    /// What came before the answer to a ping: everything that the server had to say to what was
    /// sent before.
    fn heard(&self) -> Vec<FromMedia> {
        self.send(ToMedia::Ping);
        let mut heard = Vec::new();
        loop {
            match self.receive() {
                FromMedia::Pong => return heard,
                message => heard.push(message),
            }
        }
    }

    /// Sends a message that must be refused: counted once, and the player told.
    fn refused(&self, message: ToMedia, player: u32) {
        let before = self.refusals.count();
        let what = describe(&message);
        self.send(message);
        let heard = self.heard();
        assert_eq!(self.refusals.count(), before + 1, "{what}");
        assert!(
            heard.iter().any(|message| matches!(
                message,
                FromMedia::Event { player: of, event: Event::Error(_) } if *of == player
            )),
            "{what}: {heard:?}"
        );
    }

    fn accepted(&self, message: ToMedia) -> Vec<FromMedia> {
        let before = self.refusals.count();
        let what = describe(&message);
        self.send(message);
        let heard = self.heard();
        assert_eq!(self.refusals.count(), before, "{what}");
        heard
    }
}

/// A message, without the bytes that it carries.
fn describe(message: &ToMedia) -> String {
    match message {
        ToMedia::PushData { player, data, .. } => {
            format!("PushData {player}, {} bytes", data.len())
        },
        other => format!("{other:?}"),
    }
}

fn bytes(length: usize) -> IpcSharedMemory {
    IpcSharedMemory::from_byte(7, length)
}

fn every_message_of_a_player(player: u32) -> Vec<ToMedia> {
    vec![
        ToMedia::Play { player },
        ToMedia::Pause { player },
        ToMedia::Stop { player },
        ToMedia::Seek { player, time: 1.0 },
        ToMedia::SetMute {
            player,
            muted: true,
        },
        ToMedia::SetVolume {
            player,
            volume: 0.5,
        },
        ToMedia::SetPlaybackRate { player, rate: 1.0 },
        ToMedia::SetInputSize { player, size: 1 },
        ToMedia::SetSeekable {
            player,
            seekable: true,
        },
        ToMedia::SetDownloadBuffering { player },
        ToMedia::SetAudioTrack {
            player,
            index: 0,
            enabled: true,
        },
        ToMedia::SetVideoTrack {
            player,
            index: 0,
            enabled: true,
        },
        ToMedia::PushData {
            player,
            data: bytes(1),
            more: false,
        },
        ToMedia::EndOfStream { player },
        ToMedia::SeekAck { player, ok: true },
        ToMedia::FrameDone { player, slot: 0 },
        ToMedia::Destroy { player },
    ]
}

#[test]
fn a_player_that_was_never_made_or_is_destroyed() {
    let content = Content::new();
    content.create(1);
    content.accepted(ToMedia::Destroy { player: 1 });
    for number in [1, 9] {
        for message in every_message_of_a_player(number) {
            content.refused(message, number);
        }
    }
    let handle = content.world.player(0);
    assert_eq!(handle.asked(), ["download false"]);
    assert!(handle.dropped.load(Ordering::SeqCst));
}

#[test]
fn the_number_of_a_live_player() {
    let content = Content::new();
    content.create(1);
    content.refused(
        ToMedia::Create {
            player: 1,
            stream_type: StreamType::Seekable,
            video: false,
        },
        1,
    );
    assert_eq!(content.world.count(), 1);
}

#[test]
fn more_players_than_the_limit() {
    let content = Content::new();
    for player in 0..MAX_PLAYERS as u32 {
        content.create(player);
    }
    assert!(content.heard().is_empty());
    content.refused(
        ToMedia::Create {
            player: 1000,
            stream_type: StreamType::Seekable,
            video: false,
        },
        1000,
    );
    assert_eq!(content.world.count(), MAX_PLAYERS);
}

#[test]
fn a_push_larger_than_the_limit() {
    let content = Content::new();
    content.create(1);
    content.accepted(ToMedia::PushData {
        player: 1,
        data: bytes(MAX_PUSH),
        more: false,
    });
    content.refused(
        ToMedia::PushData {
            player: 1,
            data: bytes(MAX_PUSH + 1),
            more: false,
        },
        1,
    );
    assert_eq!(
        content.world.player(0).received.lock().unwrap().len(),
        MAX_PUSH
    );
}

#[test]
fn more_pushes_than_are_answered() {
    let content = Content::new();
    content.create(1);
    content.heard();
    let handle = content.world.player(0);
    handle.full.store(true, Ordering::SeqCst);
    let push = || ToMedia::PushData {
        player: 1,
        data: bytes(1),
        more: false,
    };
    for _ in 0..MAX_PUSHES_IN_FLIGHT {
        content.accepted(push());
    }
    content.refused(push(), 1);
    handle.full.store(false, Ordering::SeqCst);
    let mut taken = 0;
    while taken < MAX_PUSHES_IN_FLIGHT {
        taken += usize::from(matches!(content.receive(), FromMedia::Taken { player: 1 }));
    }
    assert_eq!(handle.received.lock().unwrap().len(), MAX_PUSHES_IN_FLIGHT);
}

#[test]
fn the_end_of_the_stream_comes_after_the_bytes_that_wait() {
    let content = Content::new();
    content.create(1);
    content.heard();
    let handle = content.world.player(0);
    handle.full.store(true, Ordering::SeqCst);
    content.accepted(ToMedia::PushData {
        player: 1,
        data: bytes(3),
        more: false,
    });
    content.accepted(ToMedia::EndOfStream { player: 1 });
    assert!(!handle.ended.load(Ordering::SeqCst));
    handle.full.store(false, Ordering::SeqCst);
    until("the end", || handle.ended.load(Ordering::SeqCst));
    assert_eq!(handle.received.lock().unwrap().len(), 3);
}

#[test]
fn a_value_that_nothing_can_mean() {
    let content = Content::new();
    content.create(1);
    let player = 1;
    for time in [-1.0, f64::NAN, f64::INFINITY] {
        content.refused(ToMedia::Seek { player, time }, 1);
    }
    for volume in [-0.1, 1.1, f64::NAN] {
        content.refused(ToMedia::SetVolume { player, volume }, 1);
    }
    for rate in [f64::NAN, f64::NEG_INFINITY] {
        content.refused(ToMedia::SetPlaybackRate { player, rate }, 1);
    }
    content.refused(
        ToMedia::SetInputSize {
            player,
            size: u64::MAX,
        },
        1,
    );
    content.refused(
        ToMedia::SetAudioTrack {
            player,
            index: -1,
            enabled: true,
        },
        1,
    );
    content.refused(
        ToMedia::SetVideoTrack {
            player,
            index: -1,
            enabled: true,
        },
        1,
    );
    assert_eq!(content.world.player(0).asked(), ["download false"]);
}

#[test]
fn a_seek_answered_when_none_waits() {
    let content = Content::new();
    content.create(1);
    content.refused(
        ToMedia::SeekAck {
            player: 1,
            ok: true,
        },
        1,
    );
    content.send(ToMedia::Seek {
        player: 1,
        time: 2.0,
    });
    assert!(matches!(
        content.receive(),
        FromMedia::Event {
            player: 1,
            event: Event::SeekData(1000)
        }
    ));
    // Bytes that come while the seek waits are from before it, and are answered and dropped.
    let heard = content.accepted(ToMedia::PushData {
        player: 1,
        data: bytes(4),
        more: false,
    });
    let taken = || {
        heard
            .iter()
            .any(|message| matches!(message, FromMedia::Taken { player: 1 }))
    };
    if !taken() {
        assert!(matches!(content.receive(), FromMedia::Taken { player: 1 }));
    }
    content.accepted(ToMedia::SeekAck {
        player: 1,
        ok: false,
    });
    content.refused(
        ToMedia::SeekAck {
            player: 1,
            ok: true,
        },
        1,
    );
    let handle = content.world.player(0);
    until("the unlock", || handle.unlocked.lock().unwrap().is_some());
    assert_eq!(*handle.unlocked.lock().unwrap(), Some(false));
    assert!(handle.received.lock().unwrap().is_empty());
}

#[test]
fn a_frame_larger_than_the_limit_is_not_sent() {
    let content = Content::new();
    content.create(1);
    content.heard();
    let handle = content.world.player(0);
    handle.draw(frame(4097, 4096, 1));
    let heard = content.heard();
    assert!(
        matches!(
            &heard[..],
            [FromMedia::Event {
                player: 1,
                event: Event::Error(_)
            }]
        ),
        "{heard:?}"
    );
    handle.draw(frame(4096, 4096, 1));
    assert!(matches!(
        content.receive(),
        FromMedia::FrameReady { width: 4096, .. }
    ));
}

fn a_frame(message: FromMedia) -> (u8, u32, IpcSharedMemory) {
    match message {
        FromMedia::FrameReady {
            player: 1,
            slot,
            width,
            block,
            ..
        } => (slot, width, block),
        other => panic!("not a frame: {other:?}"),
    }
}

#[test]
fn a_block_is_not_written_before_it_is_done_with_and_only_the_newest_frame_waits() {
    let content = Content::new();
    content.create(1);
    content.heard();
    let handle = content.world.player(0);
    let all = |block: &IpcSharedMemory, value: u8| block.iter().all(|byte| *byte == value);

    handle.draw(frame(8, 8, 1));
    handle.draw(frame(8, 8, 2));
    let (first, _, one) = a_frame(content.receive());
    let (second, _, two) = a_frame(content.receive());
    assert_ne!(first, second);
    for value in 3..=10 {
        handle.draw(frame(8, 8, value));
    }
    // Two are in flight: nothing more is sent, and neither block has changed.
    assert!(content.heard().is_empty());
    assert!(all(&one, 1) && all(&two, 2));

    let heard = content.accepted(ToMedia::FrameDone {
        player: 1,
        slot: first,
    });
    let mut heard = heard.into_iter();
    let (third, _, ten) = a_frame(heard.next().unwrap());
    assert!(heard.next().is_none());
    assert!(third != first && third != second);
    assert!(all(&ten, 10));
    assert!(all(&two, 2) && all(&ten, 10));

    // The block that was done with is written again, and the others are not.
    handle.draw(frame(8, 8, 11));
    assert!(content.heard().is_empty());
    assert!(all(&one, 11), "the free block is used again");
    assert!(all(&two, 2) && all(&ten, 10));

    // Done with twice, or never in flight, or a slot that there is not.
    content.accepted(ToMedia::FrameDone {
        player: 1,
        slot: second,
    });
    content.refused(
        ToMedia::FrameDone {
            player: 1,
            slot: second,
        },
        1,
    );
    content.refused(ToMedia::FrameDone { player: 1, slot: 3 }, 1);
    content.refused(
        ToMedia::FrameDone {
            player: 1,
            slot: 255,
        },
        1,
    );
}

#[test]
fn a_new_size_makes_new_blocks() {
    let content = Content::new();
    content.create(1);
    content.heard();
    let handle = content.world.player(0);
    handle.draw(frame(8, 8, 1));
    let (slot, width, block) = a_frame(content.receive());
    assert_eq!((width, block.len()), (8, 256));
    content.send(ToMedia::FrameDone { player: 1, slot });
    content.heard();
    handle.draw(frame(16, 8, 2));
    let (_, width, block) = a_frame(content.receive());
    assert_eq!((width, block.len()), (16, 512));
}

#[test]
fn a_stop_drops_the_end_that_waits() {
    let content = Content::new();
    content.create(1);
    content.heard();
    let handle = content.world.player(0);
    handle.full.store(true, Ordering::SeqCst);
    content.accepted(ToMedia::PushData {
        player: 1,
        data: bytes(3),
        more: false,
    });
    content.accepted(ToMedia::EndOfStream { player: 1 });
    content.accepted(ToMedia::Stop { player: 1 });
    handle.full.store(false, Ordering::SeqCst);
    content.heard();
    std::thread::sleep(Duration::from_millis(100));
    assert!(!handle.ended.load(Ordering::SeqCst));
    assert!(handle.received.lock().unwrap().is_empty());
}

#[test]
fn what_is_too_long_or_not_finite_is_cut_before_it_is_sent() {
    let content = Content::new();
    content.create(1);
    content.heard();
    let handle = content.world.player(0);
    // Two bytes a letter, so that the limit falls inside one.
    let long = || format!("x{}", "\u{e9}".repeat(MAX_TEXT));
    let short = |text: &str| !text.is_empty() && text.len() <= MAX_TEXT;

    // Told from another thread: a long message is sent only while this one receives it.
    let tell = |event| {
        let handle = handle.clone();
        std::thread::spawn(move || handle.tell(event));
    };

    tell(PlayerEvent::Error(long()));
    let FromMedia::Event {
        event: Event::Error(text),
        ..
    } = content.receive()
    else {
        panic!("not an error");
    };
    assert!(short(&text), "{}", text.len());

    tell(PlayerEvent::MetadataUpdated(Metadata {
        duration: None,
        width: 1,
        height: 1,
        format: long(),
        is_seekable: false,
        video_tracks: vec![long(); MAX_TRACKS + 1],
        audio_tracks: vec![long(); MAX_TRACKS + 1],
        is_live: false,
        title: Some(long()),
    }));
    let FromMedia::Event {
        event: Event::MetadataUpdated(metadata),
        ..
    } = content.receive()
    else {
        panic!("not metadata");
    };
    assert!(short(&metadata.format) && short(metadata.title.as_deref().unwrap()));
    for tracks in [&metadata.video_tracks, &metadata.audio_tracks] {
        assert_eq!(tracks.len(), MAX_TRACKS);
        assert!(tracks.iter().all(|track| short(track)));
    }

    let mut ranges = vec![f64::NAN..1.0, 0.0..f64::INFINITY];
    ranges.extend(vec![0.0..1.0; MAX_RANGES + 1]);
    *handle.ranges.lock().unwrap() = Some(ranges);
    content.send(ToMedia::PushData {
        player: 1,
        data: bytes(1),
        more: false,
    });
    loop {
        if let FromMedia::Buffered {
            buffered, seekable, ..
        } = content.receive()
        {
            assert_eq!(buffered, vec![(0.0, 1.0); MAX_RANGES]);
            // What can be sought may be without an end.
            assert_eq!(seekable[0], (0.0, f64::INFINITY));
            assert_eq!(seekable[1..], vec![(0.0, 1.0); MAX_RANGES - 1]);
            break;
        }
    }
    assert_eq!(content.refusals.count(), 0);
}

#[test]
fn a_frame_whose_data_is_not_its_size_is_not_sent() {
    let content = Content::new();
    content.create(1);
    content.heard();
    let handle = content.world.player(0);
    for length in [15, 17] {
        handle.draw(frame_of_length(2, 2, length, 1));
    }
    let heard = content.heard();
    assert!(heard.is_empty(), "{heard:?}");
}

/// Whether the server passes on that the player asks for data.
fn need_data_passes(content: &Content, handle: &Handle) -> bool {
    handle.tell(PlayerEvent::NeedData);
    content.heard().iter().any(|message| {
        matches!(
            message,
            FromMedia::Event {
                event: Event::NeedData,
                ..
            }
        )
    })
}

/// The element answers `NeedData` with a seek and a new fetch, which would throw away what waits.
#[test]
fn need_data_is_held_back_while_bytes_wait() {
    let content = Content::new();
    content.create(1);
    content.heard();
    let handle = content.world.player(0);
    let push = |more| {
        content.accepted(ToMedia::PushData {
            player: 1,
            data: bytes(3),
            more,
        })
    };
    assert!(need_data_passes(&content, &handle));

    // Bytes that wait here.
    handle.full.store(true, Ordering::SeqCst);
    push(false);
    assert!(!need_data_passes(&content, &handle));
    handle.full.store(false, Ordering::SeqCst);
    until("the bytes", || handle.received.lock().unwrap().len() == 3);
    assert!(need_data_passes(&content, &handle));

    // Bytes that wait in the content process.
    push(true);
    assert!(!need_data_passes(&content, &handle));
    push(false);
    assert!(need_data_passes(&content, &handle));

    // Bytes that are dropped do not wait.
    handle.full.store(true, Ordering::SeqCst);
    push(true);
    content.accepted(ToMedia::Stop { player: 1 });
    assert!(need_data_passes(&content, &handle));
}

/// A piece is offered to a player only when it has room, so that it is moved into the player and
/// never copied for an offer that is refused.
#[test]
fn a_full_player_is_not_offered_the_bytes() {
    let content = Content::new();
    content.create(1);
    content.heard();
    let handle = content.world.player(0);
    handle.full.store(true, Ordering::SeqCst);
    content.accepted(ToMedia::PushData {
        player: 1,
        data: bytes(3),
        more: false,
    });
    content.accepted(ToMedia::Play { player: 1 });
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(handle.offers.load(Ordering::SeqCst), 0);
    handle.full.store(false, Ordering::SeqCst);
    until("the bytes", || handle.received.lock().unwrap().len() == 3);
    assert_eq!(handle.offers.load(Ordering::SeqCst), 1);
}
