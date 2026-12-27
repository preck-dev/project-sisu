// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the content process refuses of its media process. The test is the media process, and
//! sends what it likes.

mod common;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::*;
use ipc_channel::ipc::{self, IpcReceiver, IpcSender, IpcSharedMemory};
use malloc_size_of_derive::MallocSizeOf;
use preck_media::{
    Event, FromMedia, MAX_FRAME_BYTES, MAX_PUSH, MAX_PUSHES_IN_FLIGHT, MAX_RANGES, MAX_TEXT,
    MAX_TRACKS, RemoteBackend, ToMedia,
};
use servo_base::generic_channel::GenericCallback;
use servo_media::Backend;
use servo_media_player::metadata::Metadata;
use servo_media_player::video::{VideoFrame, VideoFrameRenderer};
use servo_media_player::{Player, PlayerEvent, SeekLock, StreamType};
use servo_media_traits::ClientContextId;

struct Media {
    to_content: IpcSender<FromMedia>,
    from_content: IpcReceiver<ToMedia>,
    backend: RemoteBackend,
}

impl Media {
    fn new() -> Media {
        let (to_media, from_content) = ipc::channel().unwrap();
        let (to_content, from_media) = ipc::channel().unwrap();
        Media {
            to_content,
            from_content,
            backend: remote(to_media, from_media, patient()),
        }
    }

    fn send(&self, message: FromMedia) {
        self.to_content.send(message).unwrap();
    }

    /// The next message of the content process that is not a ping. Pings are answered.
    fn receive(&self) -> ToMedia {
        // One limit for the whole wait: the pings never stop, so each message by itself would
        // always come in time.
        let start = Instant::now();
        loop {
            assert!(start.elapsed() < PATIENCE, "only pings came");
            match self.from_content.try_recv_timeout(PATIENCE).unwrap() {
                ToMedia::Ping => self.send(FromMedia::Pong),
                message => return message,
            }
        }
    }

    /// An element and its number at the media process.
    fn element(&self) -> (Element, u32) {
        let element = Element::new(&self.backend, 1, StreamType::Seekable);
        match self.receive() {
            ToMedia::Create { player, video, .. } => {
                assert!(video);
                (element, player)
            },
            other => panic!("not a create: {other:?}"),
        }
    }

    /// Sends a message that must be refused: counted, the player stopped and told, and nothing
    /// else done for it.
    fn refused(&self, message: impl FnOnce(u32) -> FromMedia) {
        let (element, player) = self.element();
        let before = self.backend.refusals().count();
        let message = message(player);
        let what = match &message {
            FromMedia::FrameReady {
                slot,
                width,
                height,
                block,
                ..
            } => format!("slot {slot}, {width}x{height}, {} bytes", block.len()),
            other => format!("{other:?}"),
        };
        self.send(message);
        assert!(
            matches!(self.receive(), ToMedia::Stop { player: of } if of == player),
            "{what}"
        );
        element.wait_for_error();
        assert_eq!(self.backend.refusals().count(), before + 1, "{what}");
        assert!(element.frames.lock().unwrap().is_empty(), "{what}");
        // What comes afterwards for it is not passed on.
        self.send(FromMedia::Event {
            player,
            event: Event::EndOfStream,
        });
        self.send(FromMedia::FrameReady {
            player,
            slot: 0,
            width: 1,
            height: 1,
            block: block(4),
        });
        drop(element_after(element));
        assert!(
            matches!(self.receive(), ToMedia::Destroy { player: of } if of == player),
            "{what}"
        );
    }
}

/// Gives the reader time, and checks that nothing more reached the element.
fn element_after(element: Element) -> Element {
    std::thread::sleep(Duration::from_millis(100));
    assert!(element.events.try_recv().is_err());
    assert!(element.frames.lock().unwrap().is_empty());
    element
}

fn block(length: usize) -> IpcSharedMemory {
    IpcSharedMemory::from_byte(9, length)
}

fn frame_of(player: u32, slot: u8, width: u32, height: u32, length: usize) -> FromMedia {
    FromMedia::FrameReady {
        player,
        slot,
        width,
        height,
        block: block(length),
    }
}

#[test]
fn a_frame_that_is_not_what_it_says() {
    let media = Media::new();
    // A slot that the pool does not have.
    media.refused(|player| frame_of(player, 3, 2, 2, 16));
    // A block that is too small, and one that is too large.
    media.refused(|player| frame_of(player, 0, 2, 2, 15));
    media.refused(|player| frame_of(player, 0, 2, 2, 17));
    // Larger than the limit, with a block of the right size.
    let bytes = MAX_FRAME_BYTES as usize + 4 * 4096;
    media.refused(|player| frame_of(player, 0, 4096, 4097, bytes));
    // No pixels, and dimensions whose product does not fit a number.
    media.refused(|player| frame_of(player, 0, 0, 2, 0));
    media.refused(|player| frame_of(player, 0, u32::MAX, u32::MAX, 4));
}

#[test]
fn a_frame_that_is_taken() {
    let media = Media::new();
    let (element, player) = media.element();
    media.send(frame_of(player, 2, 4096, 4096, MAX_FRAME_BYTES as usize));
    assert!(matches!(
        media.receive(),
        ToMedia::FrameDone { player: of, slot: 2 } if of == player
    ));
    element.wait_for("the frame", |event| {
        matches!(event, PlayerEvent::VideoFrameUpdated)
    });
    assert_eq!(*element.frames.lock().unwrap(), [(4096, 4096, 9)]);
}

fn metadata() -> Metadata {
    Metadata {
        duration: None,
        width: 1,
        height: 1,
        format: String::new(),
        is_seekable: false,
        video_tracks: vec![],
        audio_tracks: vec![],
        is_live: false,
        title: None,
    }
}

/// A page may seek as soon as it has the metadata, before the media process has sent any
/// range (issue #1488).
#[test]
fn what_can_be_sought_is_known_with_the_metadata() {
    let media = Media::new();
    for (duration, end) in [
        (None, f64::INFINITY),
        (Some(Duration::from_millis(1500)), 1.5),
    ] {
        let (element, player) = media.element();
        media.send(FromMedia::Event {
            player,
            event: Event::MetadataUpdated(Metadata {
                duration,
                is_seekable: true,
                ..metadata()
            }),
        });
        element.wait_for("the metadata", |event| {
            matches!(event, PlayerEvent::MetadataUpdated(_))
        });
        assert_eq!(element.player.lock().unwrap().seekable(), [0.0..end]);
        // Or the next element is not the next message.
        drop(element);
        assert!(matches!(
            media.receive(),
            ToMedia::Destroy { player: of } if of == player
        ));
    }
}

/// An element asks what it can seek in as soon as it has the metadata, and a clip that is
/// played again before the first `Buffered` message has to be sought to its start (issue #1270).
#[test]
fn a_seekable_clip_can_be_sought_as_soon_as_its_metadata_is_there() {
    let media = Media::new();
    let (element, player) = media.element();
    media.send(FromMedia::Event {
        player,
        event: Event::MetadataUpdated(Metadata {
            duration: Some(Duration::from_millis(96)),
            is_seekable: true,
            ..metadata()
        }),
    });
    element.wait_for("the metadata", |event| {
        matches!(event, PlayerEvent::MetadataUpdated(_))
    });
    assert_eq!(element.player.lock().unwrap().seekable(), [0.0..0.096]);
}

#[test]
fn an_event_or_a_range_outside_the_limits() {
    let media = Media::new();
    let long = || "x".repeat(MAX_TEXT + 1);
    let events = [
        Event::PositionChanged(f64::NAN),
        Event::SeekDone(f64::INFINITY),
        Event::Error(long()),
        Event::MetadataUpdated(Metadata {
            format: long(),
            ..metadata()
        }),
        Event::MetadataUpdated(Metadata {
            title: Some(long()),
            ..metadata()
        }),
        Event::MetadataUpdated(Metadata {
            video_tracks: vec![String::new(); MAX_TRACKS + 1],
            ..metadata()
        }),
        Event::MetadataUpdated(Metadata {
            audio_tracks: vec![long()],
            ..metadata()
        }),
    ];
    for event in events {
        media.refused(|player| FromMedia::Event { player, event });
    }
    let too_many = vec![(0.0, 1.0); MAX_RANGES + 1];
    let endless = vec![(0.0, f64::INFINITY)];
    for (buffered, seekable) in [
        (too_many.clone(), vec![]),
        (vec![], too_many),
        (endless, vec![]),
        (vec![], vec![(0.0, f64::NEG_INFINITY)]),
        (vec![], vec![(0.0, f64::NAN)]),
        (vec![], vec![(f64::INFINITY, f64::INFINITY)]),
    ] {
        media.refused(|player| FromMedia::Buffered {
            player,
            buffered,
            seekable,
        });
    }
}

#[test]
fn what_is_for_a_player_that_is_gone_is_dropped() {
    let media = Media::new();
    let (element, player) = media.element();
    let events = element.events;
    drop(element.player);
    assert!(matches!(
        media.receive(),
        ToMedia::Destroy { player: of } if of == player
    ));
    for number in [player, player + 100] {
        media.send(FromMedia::Event {
            player: number,
            event: Event::EndOfStream,
        });
        media.send(frame_of(number, 0, 1, 1, 4));
        media.send(FromMedia::Taken { player: number });
    }
    std::thread::sleep(Duration::from_millis(100));
    assert!(events.try_recv().is_err());
    assert!(element.frames.lock().unwrap().is_empty());
    assert_eq!(media.backend.refusals().count(), 0);
    // And nothing is said for it: the next message is the next player's.
    media.element();
}

#[test]
fn a_second_seek_before_the_first_is_answered() {
    let media = Media::new();
    let (element, player) = media.element();
    let seek = || FromMedia::Event {
        player,
        event: Event::SeekData(5),
    };
    media.send(seek());
    let first = element.wait_for("the seek", |event| {
        matches!(event, PlayerEvent::SeekData(5, _))
    });
    media.send(seek());
    assert!(matches!(media.receive(), ToMedia::Stop { .. }));
    element.wait_for_error();
    assert_eq!(media.backend.refusals().count(), 1);
    drop(first);
}

#[test]
fn a_seek_that_is_forgotten_is_answered_no() {
    let media = Media::new();
    let (element, player) = media.element();
    media.send(FromMedia::Event {
        player,
        event: Event::SeekData(5),
    });
    drop(element.wait_for("the seek", |event| {
        matches!(event, PlayerEvent::SeekData(5, _))
    }));
    assert!(matches!(
        media.receive(),
        ToMedia::SeekAck { player: of, ok: false } if of == player
    ));
}

impl Media {
    /// What the content process sends in the next half second, pings apart.
    fn sent(&self) -> Vec<ToMedia> {
        let start = Instant::now();
        let mut sent = Vec::new();
        while start.elapsed() < Duration::from_millis(500) {
            match self
                .from_content
                .try_recv_timeout(Duration::from_millis(20))
            {
                Ok(ToMedia::Ping) => self.send(FromMedia::Pong),
                Ok(message) => sent.push(message),
                Err(_) => {},
            }
        }
        sent
    }

    /// More bytes than are in flight at once, and the end: two pushes and the end wait.
    fn push_all_and_end(&self, element: &Element) {
        let player = element.player.lock().unwrap();
        for _ in 0..MAX_PUSHES_IN_FLIGHT + 2 {
            player.push_data(vec![1; MAX_PUSH]).unwrap();
        }
        player.end_of_stream().unwrap();
        drop(player);
        for _ in 0..MAX_PUSHES_IN_FLIGHT {
            assert!(matches!(self.receive(), ToMedia::PushData { .. }));
        }
    }

    fn seek_data(&self, element: &Element, player: u32) -> SeekLock {
        self.send(FromMedia::Event {
            player,
            event: Event::SeekData(5),
        });
        match element
            .wait_for("the seek", |event| {
                matches!(event, PlayerEvent::SeekData(..))
            })
            .pop()
        {
            Some(PlayerEvent::SeekData(_, lock)) => lock,
            _ => unreachable!(),
        }
    }

    fn all_taken(&self, player: u32) {
        for _ in 0..MAX_PUSHES_IN_FLIGHT {
            self.send(FromMedia::Taken { player });
        }
    }
}

#[test]
fn the_end_of_the_old_stream_is_not_sent_after_a_seek() {
    let media = Media::new();
    let (element, player) = media.element();
    media.push_all_and_end(&element);
    media.seek_data(&element, player).unlock(true);
    assert!(matches!(media.receive(), ToMedia::SeekAck { ok: true, .. }));
    media.all_taken(player);
    let sent = media.sent();
    assert!(sent.is_empty(), "{sent:?}");
}

#[test]
fn the_end_of_the_stream_is_not_sent_after_a_stop() {
    let media = Media::new();
    let (element, player) = media.element();
    media.push_all_and_end(&element);
    element.player.lock().unwrap().stop().unwrap();
    assert!(matches!(media.receive(), ToMedia::Stop { .. }));
    media.all_taken(player);
    let sent = media.sent();
    assert!(sent.is_empty(), "{sent:?}");
}

#[test]
fn an_end_during_a_seek_is_not_sent() {
    let media = Media::new();
    let (element, player) = media.element();
    let lock = media.seek_data(&element, player);
    element.player.lock().unwrap().end_of_stream().unwrap();
    lock.unlock(true);
    assert!(matches!(media.receive(), ToMedia::SeekAck { ok: true, .. }));
    let sent = media.sent();
    assert!(sent.is_empty(), "{sent:?}");
}

/// Where the test leaves the player for the renderer to take.
type Held = Arc<Mutex<Option<Arc<Mutex<dyn Player>>>>>;

/// Destroys its player while it draws, as another thread may while the reader draws.
#[derive(MallocSizeOf)]
struct DestroysItsPlayer(#[ignore_malloc_size_of = "a test"] Held);

impl VideoFrameRenderer for DestroysItsPlayer {
    fn render(&mut self, _: VideoFrame) {
        drop(self.0.lock().unwrap().take());
    }
}

#[test]
fn nothing_is_sent_for_a_player_that_is_destroyed_while_its_frame_is_drawn() {
    let media = Media::new();
    let held = Arc::new(Mutex::new(None));
    let events = GenericCallback::new(|_| {}).unwrap();
    let player = media.backend.create_player(
        &ClientContextId::build(1, 1),
        StreamType::Seekable,
        events,
        Some(Arc::new(Mutex::new(DestroysItsPlayer(held.clone())))),
        None,
        Box::new(NoGl),
    );
    *held.lock().unwrap() = Some(player);
    let ToMedia::Create { player, .. } = media.receive() else {
        panic!("not a create");
    };
    media.send(frame_of(player, 0, 1, 1, 4));
    assert!(matches!(media.receive(), ToMedia::Destroy { .. }));
    let sent = media.sent();
    assert!(sent.is_empty(), "{sent:?}");
}

#[test]
fn a_message_that_cannot_be_read_ends_the_media_process() {
    let media = Media::new();
    let (element, _) = media.element();
    // No message begins like this.
    media
        .to_content
        .clone()
        .to_opaque()
        .to::<u32>()
        .send(u32::MAX)
        .unwrap();
    element.wait_for_error();
    assert_eq!(media.backend.refusals().count(), 1);
}

/// Each piece says whether more wait behind it: the media process holds `NeedData` back then.
#[test]
fn a_push_says_whether_more_bytes_wait() {
    let media = Media::new();
    let (element, player) = media.element();
    element
        .player
        .lock()
        .unwrap()
        .push_data(vec![1; (MAX_PUSHES_IN_FLIGHT + 2) * MAX_PUSH])
        .unwrap();
    let more = || match media.receive() {
        ToMedia::PushData { more, .. } => more,
        other => panic!("not a push: {other:?}"),
    };
    for _ in 0..MAX_PUSHES_IN_FLIGHT {
        assert!(more());
    }
    media.send(FromMedia::Taken { player });
    assert!(more());
    media.send(FromMedia::Taken { player });
    assert!(!more());
}
