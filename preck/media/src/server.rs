// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The media process's end.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use ipc_channel::ipc::{IpcReceiver, IpcSender, IpcSharedMemory};
use ipc_channel::{IpcError, TryRecvError};
use malloc_size_of_derive::MallocSizeOf;
use servo_base::generic_channel::GenericCallback;
use servo_media::Backend;
use servo_media_player::context::{GlApi, GlContext, NativeDisplay, PlayerGLContext};
use servo_media_player::metadata::Metadata;
use servo_media_player::video::{VideoFrame, VideoFrameRenderer};
use servo_media_player::{Player, PlayerEvent, SeekLock};
use servo_media_traits::ClientContextId;

use crate::protocol::{Event, FromMedia, TimeRanges, ToMedia};
use crate::rules::{self, Held, Reason, Refusals};
use crate::{FRAMES_IN_FLIGHT, MAX_RANGES, MAX_TEXT, MAX_TRACKS, POOL_BLOCKS};

/// How soon the server looks again after a player that has not taken all that waits for it.
const TICK: Duration = Duration::from_millis(20);
/// The longest wait before a player that is not playing is offered its bytes again.
const SLOWEST_TICK: Duration = Duration::from_secs(1);
/// How often the buffered and seekable ranges are asked for.
const RANGES_EVERY: Duration = Duration::from_millis(250);
/// How many times in a row the ranges of a player that is not playing are the same before
/// nobody asks again, until the next message about it.
const QUIET_ROUNDS: u8 = 4;

/// Where the server and the threads of its players write.
struct Out(Mutex<IpcSender<FromMedia>>);

impl Out {
    /// Whether the message was sent.
    fn send(&self, message: FromMedia) -> bool {
        let sent = self.0.lock().unwrap().send(message);
        match &sent {
            Ok(()) => {},
            // A region could not be copied.
            Err(error @ IpcError::SerializationError(_)) => {
                log::warn!("preck-media: a message was not sent: {error}");
            },
            Err(error) => log::debug!("preck-media: the content process is gone: {error}"),
        }
        sent.is_ok()
    }

    fn error(&self, player: u32, text: &str) {
        self.send(FromMedia::Event {
            player,
            event: Event::Error(truncated(text.to_owned())),
        });
    }
}

/// The blocks of one player's frames. A block is written only while its slot is not in flight.
#[derive(Default)]
struct Pool {
    blocks: [Option<IpcSharedMemory>; POOL_BLOCKS],
    sizes: [(u32, u32); POOL_BLOCKS],
    in_flight: [bool; POOL_BLOCKS],
    /// The slot that holds the newest frame that could not be sent yet.
    waiting: Option<usize>,
}

impl Pool {
    fn in_flight_count(&self) -> usize {
        self.in_flight
            .iter()
            .filter(|in_flight| **in_flight)
            .count()
    }

    /// Copies a frame into a block that the content process does not hold. A frame that waits is
    /// overwritten: only the newest matters.
    fn write(&mut self, width: u32, height: u32, data: &[u8]) {
        // At most `FRAMES_IN_FLIGHT` of the `POOL_BLOCKS` are in flight, so one is free.
        let Some(slot) = self
            .waiting
            .or_else(|| self.in_flight.iter().position(|in_flight| !in_flight))
        else {
            return;
        };
        match &mut self.blocks[slot] {
            Some(block) if block.len() == data.len() => {
                // SAFETY: the slot is not in flight, so the content process does not read the
                // block, and only this function writes it, under the pool's lock.
                #[expect(unsafe_code)]
                unsafe {
                    block.deref_mut().copy_from_slice(data);
                }
            },
            block => match IpcSharedMemory::try_from_bytes(data) {
                Ok(made) => *block = Some(made),
                Err(error) => {
                    log::warn!("preck-media: a frame is dropped: no shared memory: {error}");
                    return;
                },
            },
        }
        self.sizes[slot] = (width, height);
        self.waiting = Some(slot);
    }

    /// Sends the frame that waits, if there is room for it.
    fn flush(&mut self, player: u32, out: &Out) {
        if self.in_flight_count() >= FRAMES_IN_FLIGHT {
            return;
        }
        let Some(slot) = self.waiting.take() else {
            return;
        };
        let block = match self.blocks[slot].as_ref().map(IpcSharedMemory::try_clone) {
            Some(Ok(block)) => block,
            Some(Err(error)) => {
                log::warn!("preck-media: a frame is dropped: no shared memory: {error}");
                return;
            },
            None => return,
        };
        let (width, height) = self.sizes[slot];
        // A frame that was not sent (the copy that the message takes can fail too) is not in
        // flight: nobody will give its slot back.
        self.in_flight[slot] = out.send(FromMedia::FrameReady {
            player,
            slot: slot as u8,
            width,
            height,
            block,
        });
    }
}

/// What the threads of one player share with the server.
struct Shared {
    number: u32,
    out: Arc<Out>,
    pool: Mutex<Pool>,
    /// The lock of the seek that the player waits in.
    seek: Mutex<Option<SeekLock>>,
    /// The seeks that are being unlocked: the player has not said that it has finished with them.
    unlocking: AtomicUsize,
    /// Bytes wait to be given to the player, here or in the content process.
    bytes_wait: AtomicBool,
}

/// Marks a seek as being unlocked until it is dropped, which a panic of `unlock` does too.
struct Unlocking(Arc<Shared>);

impl Unlocking {
    fn new(shared: Arc<Shared>) -> Self {
        shared.unlocking.fetch_add(1, Ordering::SeqCst);
        Unlocking(shared)
    }
}

impl Drop for Unlocking {
    fn drop(&mut self) {
        self.0.unlocking.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Shared {
    fn event(&self, event: PlayerEvent) {
        let event = match event {
            PlayerEvent::EndOfStream => Event::EndOfStream,
            PlayerEvent::EnoughData => Event::EnoughData,
            PlayerEvent::Error(text) => Event::Error(truncated(text)),
            // The frame itself says so.
            PlayerEvent::VideoFrameUpdated => return,
            PlayerEvent::MetadataUpdated(metadata) => Event::MetadataUpdated(bounded(metadata)),
            PlayerEvent::DurationChanged(duration) => Event::DurationChanged(duration),
            // The element answers this with a seek and a new fetch, which would throw away what
            // waits. The player asks again when it has used up what it is about to be given.
            PlayerEvent::NeedData if self.bytes_wait.load(Ordering::SeqCst) => return,
            PlayerEvent::NeedData => Event::NeedData,
            PlayerEvent::PositionChanged(position) if position.is_finite() => {
                Event::PositionChanged(position)
            },
            PlayerEvent::SeekDone(position) if position.is_finite() => Event::SeekDone(position),
            PlayerEvent::PositionChanged(_) | PlayerEvent::SeekDone(_) => return,
            PlayerEvent::SeekData(offset, lock) => {
                *self.seek.lock().unwrap() = Some(lock);
                Event::SeekData(offset)
            },
            PlayerEvent::StateChanged(state) => Event::StateChanged(state),
        };
        self.out.send(FromMedia::Event {
            player: self.number,
            event,
        });
    }

    fn seek_waiting(&self) -> bool {
        self.seek.lock().unwrap().is_some()
    }
}

fn truncated(mut text: String) -> String {
    let mut end = text.len().min(MAX_TEXT);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
    text
}

fn bounded(mut metadata: Metadata) -> Metadata {
    metadata.format = truncated(metadata.format);
    metadata.title = metadata.title.map(truncated);
    for tracks in [&mut metadata.video_tracks, &mut metadata.audio_tracks] {
        tracks.truncate(MAX_TRACKS);
        for track in tracks.iter_mut() {
            *track = truncated(std::mem::take(track));
        }
    }
    metadata
}

/// What the player of a video element is given to draw into.
#[derive(MallocSizeOf)]
struct Renderer {
    #[ignore_malloc_size_of = "shared with the server"]
    shared: Arc<Shared>,
}

impl VideoFrameRenderer for Renderer {
    fn render(&mut self, frame: VideoFrame) {
        if frame.is_gl_texture() {
            return;
        }
        let shared = &self.shared;
        let (Ok(width), Ok(height)) = (
            u32::try_from(frame.get_width()),
            u32::try_from(frame.get_height()),
        ) else {
            return;
        };
        let Some(bytes) = rules::frame_bytes(width, height) else {
            shared
                .out
                .error(shared.number, "a video frame is larger than the limit");
            return;
        };
        let data = frame.get_data();
        if data.len() as u64 != bytes {
            log::warn!(
                "preck-media: a frame of {width}x{height} has {} bytes",
                data.len()
            );
            return;
        }
        let mut pool = shared.pool.lock().unwrap();
        pool.write(width, height, &data);
        pool.flush(shared.number, &shared.out);
    }
}

/// The media process has no graphics context.
struct NoGlContext;

impl PlayerGLContext for NoGlContext {
    fn get_gl_context(&self) -> GlContext {
        GlContext::Unknown
    }
    fn get_native_display(&self) -> NativeDisplay {
        NativeDisplay::Unknown
    }
    fn get_gl_api(&self) -> GlApi {
        GlApi::None
    }
}

/// A live player.
struct Live {
    player: Arc<Mutex<dyn Player>>,
    shared: Arc<Shared>,
    /// The bytes that the player has not taken yet, at most `MAX_PUSHES_IN_FLIGHT` of them, and
    /// for each whether more waited behind it in the content process.
    pushes: VecDeque<(Vec<u8>, bool)>,
    /// The end of the stream comes after the bytes.
    end: bool,
    /// Whether bytes have come, so that there is something to ask the ranges of.
    fed: bool,
    ranges: (TimeRanges, TimeRanges),
    playing: bool,
    /// How often the ranges were the same since the last message about this player.
    quiet: u8,
}

impl Live {
    fn held(&self) -> Held {
        Held {
            pushes: self.pushes.len(),
            slots_in_flight: self.shared.pool.lock().unwrap().in_flight,
            seek_waiting: self.shared.seek_waiting(),
        }
    }

    /// Forgets the bytes that wait, and says so for each.
    fn drop_pushes(&mut self) {
        for _ in self.pushes.drain(..) {
            self.shared.out.send(FromMedia::Taken {
                player: self.shared.number,
            });
        }
        self.shared.bytes_wait.store(false, Ordering::SeqCst);
        self.end = false;
    }

    /// Gives the player what it will take of the bytes that wait.
    fn feed(&mut self) {
        // What waited when a seek began is from before it.
        if self.shared.seek_waiting() {
            self.drop_pushes();
            return;
        }
        // A player drops what it is given before it has finished the seek, and says nothing:
        // bytes and end wait here.
        if self.shared.unlocking.load(Ordering::SeqCst) > 0 {
            return;
        }
        while !self.pushes.is_empty() {
            let player = self.player.lock().unwrap();
            // Asked first, so that the bytes are moved into the player and never copied: a
            // piece that is refused is gone. If it is full, ask again at the next tick.
            if !player.has_room() {
                return;
            }
            let Some((data, more)) = self.pushes.pop_front() else {
                return;
            };
            // Said before the player has them: what it asks once it has used them up counts.
            self.shared
                .bytes_wait
                .store(more || !self.pushes.is_empty(), Ordering::SeqCst);
            if let Err(error) = player.push_data(data) {
                log::warn!("preck-media: could not push data: {error:?}");
            }
            drop(player);
            // What it took may change the ranges, however late it takes it.
            self.quiet = 0;
            self.shared.out.send(FromMedia::Taken {
                player: self.shared.number,
            });
        }
        if std::mem::take(&mut self.end) {
            self.quiet = 0;
            if let Err(error) = self.player.lock().unwrap().end_of_stream() {
                log::warn!("preck-media: could not end the stream: {error:?}");
            }
        }
    }

    /// Whether bytes or the end wait to be given to the player.
    fn waits(&self) -> bool {
        !self.pushes.is_empty() || self.end
    }

    /// Whether the ranges may still change without a message that says so.
    fn watches_ranges(&self) -> bool {
        self.fed && (self.playing || self.quiet < QUIET_ROUNDS)
    }

    fn report_ranges(&mut self) {
        if !self.watches_ranges() {
            return;
        }
        let ranges = {
            let player = self.player.lock().unwrap();
            // Only what can be sought may be without an end: the length is not known yet.
            let pairs = |ranges: Vec<std::ops::Range<f64>>, endless: bool| -> TimeRanges {
                ranges
                    .into_iter()
                    .map(|range| (range.start, range.end))
                    .filter(|&range| rules::range_is_within_limits(range, endless))
                    .take(MAX_RANGES)
                    .collect()
            };
            (
                pairs(player.buffered(), false),
                pairs(player.seekable(), true),
            )
        };
        if ranges == self.ranges {
            self.quiet = self.quiet.saturating_add(1);
        } else {
            self.quiet = 0;
            self.ranges = ranges;
            self.shared.out.send(FromMedia::Buffered {
                player: self.shared.number,
                buffered: self.ranges.0.clone(),
                seekable: self.ranges.1.clone(),
            });
        }
    }
}

struct Server<'a> {
    backend: &'a dyn Backend,
    out: Arc<Out>,
    players: HashMap<u32, Live>,
    refusals: Arc<Refusals>,
}

fn number_of(message: &ToMedia) -> Option<u32> {
    match message {
        ToMedia::Create { player, .. } |
        ToMedia::Play { player } |
        ToMedia::Pause { player } |
        ToMedia::Stop { player } |
        ToMedia::Seek { player, .. } |
        ToMedia::SetMute { player, .. } |
        ToMedia::SetVolume { player, .. } |
        ToMedia::SetPlaybackRate { player, .. } |
        ToMedia::SetInputSize { player, .. } |
        ToMedia::SetSeekable { player, .. } |
        ToMedia::SetDownloadBuffering { player } |
        ToMedia::SetAudioTrack { player, .. } |
        ToMedia::SetVideoTrack { player, .. } |
        ToMedia::PushData { player, .. } |
        ToMedia::EndOfStream { player } |
        ToMedia::SeekAck { player, .. } |
        ToMedia::FrameDone { player, .. } |
        ToMedia::Destroy { player } => Some(*player),
        ToMedia::Ping => None,
    }
}

impl Server<'_> {
    /// How long there is nothing to do if no message comes; `None` is until one does. Frames and
    /// events are sent by the players' own threads and need no turn of this one.
    fn wait(&self, retry: Duration) -> Option<Duration> {
        self.players
            .values()
            .filter_map(|live| {
                let feed = live
                    .waits()
                    .then_some(if live.playing { TICK } else { retry });
                let ranges = live.watches_ranges().then_some(RANGES_EVERY);
                feed.into_iter().chain(ranges).min()
            })
            .min()
    }

    fn handle(&mut self, message: ToMedia) {
        let number = number_of(&message);
        let held = number.and_then(|number| self.players.get(&number).map(Live::held));
        if let Err(reason) = rules::to_media(&message, held, self.players.len()) {
            self.refuse(number, reason);
            return;
        }
        let Some(number) = number else {
            self.out.send(FromMedia::Pong);
            return;
        };
        if let ToMedia::Create {
            stream_type, video, ..
        } = message
        {
            self.create(number, stream_type, video);
            return;
        }
        if let ToMedia::Destroy { .. } = message {
            self.players.remove(&number);
            return;
        }
        let Some(live) = self.players.get_mut(&number) else {
            return;
        };
        live.quiet = 0;
        let result = match message {
            ToMedia::Play { .. } => {
                live.playing = true;
                live.player.lock().unwrap().play()
            },
            ToMedia::Pause { .. } => {
                live.playing = false;
                live.player.lock().unwrap().pause()
            },
            ToMedia::Stop { .. } => {
                live.playing = false;
                live.drop_pushes();
                live.player.lock().unwrap().stop()
            },
            ToMedia::Seek { time, .. } => live.player.lock().unwrap().seek(time),
            ToMedia::SetMute { muted, .. } => live.player.lock().unwrap().set_mute(muted),
            ToMedia::SetVolume { volume, .. } => live.player.lock().unwrap().set_volume(volume),
            ToMedia::SetPlaybackRate { rate, .. } => {
                live.player.lock().unwrap().set_playback_rate(rate)
            },
            ToMedia::SetInputSize { size, .. } => live.player.lock().unwrap().set_input_size(size),
            ToMedia::SetSeekable { seekable, .. } => {
                live.player.lock().unwrap().set_seekable(seekable)
            },
            ToMedia::SetDownloadBuffering { .. } => live
                .player
                .lock()
                .unwrap()
                .set_download_buffering_enabled(false),
            ToMedia::SetAudioTrack { index, enabled, .. } => {
                live.player.lock().unwrap().set_audio_track(index, enabled)
            },
            ToMedia::SetVideoTrack { index, enabled, .. } => {
                live.player.lock().unwrap().set_video_track(index, enabled)
            },
            ToMedia::PushData { data, more, .. } => {
                live.fed = true;
                live.shared.bytes_wait.store(true, Ordering::SeqCst);
                live.pushes.push_back((data.to_vec(), more));
                Ok(())
            },
            ToMedia::EndOfStream { .. } => {
                live.end = !live.shared.seek_waiting();
                Ok(())
            },
            ToMedia::SeekAck { ok, .. } => {
                live.drop_pushes();
                if let Some(lock) = live.shared.seek.lock().unwrap().take() {
                    // `unlock` waits for the player's answer, and panics if the player is gone:
                    // neither is allowed to stop the server.
                    let unlocking = Unlocking::new(live.shared.clone());
                    thread::spawn(move || {
                        let _unlocking = unlocking;
                        lock.unlock(ok);
                    });
                }
                Ok(())
            },
            ToMedia::FrameDone { slot, .. } => {
                let mut pool = live.shared.pool.lock().unwrap();
                pool.in_flight[usize::from(slot)] = false;
                pool.flush(number, &self.out);
                Ok(())
            },
            ToMedia::Create { .. } | ToMedia::Destroy { .. } | ToMedia::Ping => Ok(()),
        };
        if let Err(error) = result {
            log::warn!("preck-media: a player could not do what was asked: {error:?}");
        }
    }

    fn create(&mut self, number: u32, stream_type: servo_media_player::StreamType, video: bool) {
        let shared = Arc::new(Shared {
            number,
            out: self.out.clone(),
            pool: Default::default(),
            seek: Default::default(),
            unlocking: Default::default(),
            bytes_wait: Default::default(),
        });
        let events = shared.clone();
        let callback = GenericCallback::new(move |event| match event {
            Ok(event) => events.event(event),
            Err(error) => log::warn!("preck-media: an event of a player was lost: {error:?}"),
        });
        let Ok(callback) = callback else {
            self.out
                .error(number, "the player's channel could not be made");
            return;
        };
        let renderer = video.then(|| {
            Arc::new(Mutex::new(Renderer {
                shared: shared.clone(),
            })) as Arc<Mutex<dyn VideoFrameRenderer>>
        });
        let player = self.backend.create_player(
            // A media process has one content process; the contexts are kept there.
            &ClientContextId::build(1, 1),
            stream_type,
            callback,
            renderer,
            None,
            Box::new(NoGlContext),
        );
        // There is no file to buffer a download in.
        if let Err(error) = player.lock().unwrap().set_download_buffering_enabled(false) {
            log::warn!("preck-media: could not switch download buffering off: {error:?}");
        }
        self.players.insert(
            number,
            Live {
                player,
                shared,
                pushes: VecDeque::new(),
                end: false,
                fed: false,
                ranges: Default::default(),
                playing: false,
                quiet: 0,
            },
        );
    }

    fn refuse(&mut self, number: Option<u32>, reason: Reason) {
        self.refusals.refuse(number, reason);
        if let Some(number) = number {
            self.out
                .error(number, "the media process refused a message");
        }
    }
}

/// Serves the content process at the other end of the two channels, with the players of
/// `backend`, until that process is gone.
pub fn serve(
    backend: &dyn Backend,
    from_content: IpcReceiver<ToMedia>,
    to_content: IpcSender<FromMedia>,
    refusals: Arc<Refusals>,
) {
    let mut server = Server {
        backend,
        out: Arc::new(Out(Mutex::new(to_content))),
        players: HashMap::new(),
        refusals,
    };
    let mut ranges_asked = Instant::now();
    // How long a player that is not playing is left alone before it is offered its bytes again.
    let mut retry = TICK;
    loop {
        let message = match server.wait(retry) {
            Some(wait) => from_content.try_recv_timeout(wait),
            // Nothing to do until the content process says something.
            None => from_content.recv().map_err(TryRecvError::IpcError),
        };
        match message {
            Ok(message) => {
                retry = TICK;
                server.handle(message);
            },
            Err(TryRecvError::Empty) => retry = (retry * 2).min(SLOWEST_TICK),
            Err(TryRecvError::IpcError(IpcError::SerializationError(error))) => {
                server.refusals.refuse(None, error);
            },
            Err(TryRecvError::IpcError(_)) => return,
        }
        let ask_ranges = ranges_asked.elapsed() >= RANGES_EVERY;
        if ask_ranges {
            ranges_asked = Instant::now();
        }
        for live in server.players.values_mut() {
            live.feed();
            if ask_ranges {
                live.report_ranges();
            }
        }
    }
}
