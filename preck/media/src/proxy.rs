// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The content process's end. Nothing that script calls here waits for the media process: what it
//! asks is answered from what the proxy keeps, and what it says is put in a queue that a thread of
//! its own sends.

use std::collections::{HashMap, VecDeque};
use std::ops::Range;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::thread;
use std::time::{Duration, Instant};

use ipc_channel::IpcError;
use ipc_channel::ipc::{IpcReceiver, IpcSender, IpcSharedMemory};
use malloc_size_of::{MallocSizeOf, MallocSizeOfOps};
use malloc_size_of_derive::MallocSizeOf;
use servo_base::generic_channel::{self, GenericCallback};
use servo_media::{Backend, SupportsMediaType};
use servo_media_player::audio::AudioRenderer;
use servo_media_player::context::PlayerGLContext;
use servo_media_player::video::{Buffer, VideoFrame, VideoFrameData, VideoFrameRenderer};
use servo_media_player::{Player, PlayerError, PlayerEvent, SeekLock, SeekLockMsg, StreamType};
use servo_media_streams::capture::MediaTrackConstraintSet;
use servo_media_streams::device_monitor::MediaDeviceMonitor;
use servo_media_streams::registry::MediaStreamId;
use servo_media_streams::{MediaOutput, MediaSocket, MediaStreamType};
use servo_media_traits::{ClientContextId, MediaInstance, MediaInstanceError};

use crate::protocol::{Event, FromMedia, TimeRanges, ToMedia, TypeTable};
use crate::rules::{self, Reason, Refusals};
use crate::{MAX_BACKLOG, MAX_PLAYERS, MAX_PUSH, MAX_PUSHES_IN_FLIGHT};

/// What the elements are told of a media process that has ended or does not answer.
const GONE: &str = "the media process is gone";

/// What an element is told when bytes of its player could not be put in shared memory.
const NO_REGION: &str = "no shared memory for the media data";

/// How often the media process is asked whether it is there, while there are players, and how
/// long it has to answer.
#[derive(Clone, Copy, Debug)]
pub struct Timeouts {
    pub ping_every: Duration,
    pub answer_within: Duration,
}

impl Default for Timeouts {
    fn default() -> Self {
        Timeouts {
            ping_every: Duration::from_secs(1),
            answer_within: Duration::from_secs(5),
        }
    }
}

/// The two ends that a content process has of the channel to its media process.
pub type Channels = (IpcSender<ToMedia>, IpcReceiver<FromMedia>);

/// Who starts the media processes of a content process: in the browser, the first process.
pub trait Starter: Send + Sync + 'static {
    /// Starts a media process. This is called on a thread of its own and may take long, but it
    /// has to return: `None` if no process can be started, which gives the players an error.
    fn start(&self, page: ClientContextId) -> Option<Channels>;

    /// The process that [`Starter::start`] gave last is of no more use: it ended, does not
    /// answer, or sent what was refused. Called before the next `start`. It must not wait.
    fn lost(&self, page: ClientContextId);
}

/// Where the channel of a connection comes from.
enum Link {
    Given(Channels),
    Started(Arc<dyn Starter>, ClientContextId),
}

struct Players {
    live: HashMap<u32, Weak<Proxy>>,
    /// The media process of this connection ended or stopped answering.
    gone: bool,
}

/// What wakes the watchdog, which otherwise sleeps until it has something to do.
enum Wake {
    /// The media process is there: only now can it be asked anything.
    Connected,
    /// A player was made: from now on the media process is asked whether it is there.
    Player,
    /// The media process answered.
    Pong,
}

struct Connection {
    to_media: Sender<ToMedia>,
    watchdog: Sender<Wake>,
    players: Mutex<Players>,
    refusals: Arc<Refusals>,
    /// Who is told that the process is lost, once it has been started.
    starter: Option<(Arc<dyn Starter>, ClientContextId)>,
    started: AtomicBool,
}

impl Connection {
    /// A connection to one media process. It does not wait for the process: what is said before
    /// it is there is queued.
    fn open(link: Link, refusals: Arc<Refusals>, timeouts: Timeouts) -> Arc<Self> {
        let (queue, queued) = mpsc::channel::<ToMedia>();
        let (watchdog, woken) = mpsc::channel::<Wake>();
        let connection = Arc::new(Connection {
            to_media: queue,
            watchdog,
            players: Mutex::new(Players {
                live: HashMap::new(),
                gone: false,
            }),
            refusals,
            starter: match &link {
                Link::Given(_) => None,
                Link::Started(starter, page) => Some((starter.clone(), *page)),
            },
            started: AtomicBool::new(false),
        });
        let weak = Arc::downgrade(&connection);
        let watching = thread::Builder::new()
            .name("preck-media watchdog".to_owned())
            .spawn(move || watch(weak, woken, timeouts));
        let weak = Arc::downgrade(&connection);
        let writing = watching.and_then(|_| {
            thread::Builder::new()
                .name("preck-media writer".to_owned())
                .spawn(move || write(weak, link, queued))
        });
        if let Err(error) = writing {
            log::warn!("preck-media: no thread for the media process: {error}");
            connection.lose();
        }
        connection
    }

    fn send(&self, message: ToMedia) {
        // The writer ends only when the media process is gone, which the reader says.
        let _ = self.to_media.send(message);
    }

    /// The players. A thread that panicked while it held them does not take them from the
    /// others: they are still to be told.
    fn players(&self) -> MutexGuard<'_, Players> {
        self.players.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn proxy(&self, number: u32) -> Option<Arc<Proxy>> {
        self.players().live.get(&number).and_then(Weak::upgrade)
    }

    fn proxies(&self) -> Vec<Arc<Proxy>> {
        let players = self.players();
        players.live.values().filter_map(Weak::upgrade).collect()
    }

    /// Gives every player of this connection an error, at once, and every later one too.
    fn lose(&self) {
        {
            let mut players = self.players();
            if std::mem::replace(&mut players.gone, true) {
                return;
            }
            // Under the lock, so that it is said before anybody sees that the connection is
            // gone and starts the next process.
            if let Some((starter, page)) = &self.starter &&
                self.started.load(Ordering::SeqCst)
            {
                starter.lost(*page);
            }
        }
        for proxy in self.proxies() {
            proxy.fail(GONE);
        }
    }

    fn receive(self: &Arc<Self>, message: FromMedia) {
        let number = match &message {
            FromMedia::Event { player, .. } |
            FromMedia::FrameReady { player, .. } |
            FromMedia::Buffered { player, .. } |
            FromMedia::Taken { player } => Some(*player),
            FromMedia::Pong => None,
        };
        // An event of a player that is gone is dropped.
        let proxy = number.and_then(|number| self.proxy(number));
        if let Err(reason) = rules::from_media(&message) {
            self.refusals.refuse(number, reason);
            if let Some(proxy) = proxy {
                self.refused(&proxy);
            }
            return;
        }
        let Some(proxy) = proxy else {
            return;
        };
        if proxy.local().failed {
            return;
        }
        match message {
            FromMedia::Event { event, .. } => self.event(&proxy, event),
            FromMedia::FrameReady {
                slot,
                width,
                height,
                block,
                ..
            } => {
                proxy.draw(width, height, &block);
                proxy.say(self, |number| ToMedia::FrameDone {
                    player: number,
                    slot,
                });
            },
            FromMedia::Buffered {
                buffered, seekable, ..
            } => {
                let mut local = proxy.local();
                local.buffered = buffered;
                local.seekable = seekable;
            },
            FromMedia::Taken { .. } => {
                let mut local = proxy.local();
                local.in_flight = local.in_flight.saturating_sub(1);
                proxy.pump(self, local);
            },
            FromMedia::Pong => {},
        }
    }

    /// A message for this player was refused: it is done for.
    fn refused(&self, proxy: &Proxy) {
        proxy.say(self, |number| ToMedia::Stop { player: number });
        proxy.fail("a message of the media process was refused");
    }

    fn event(self: &Arc<Self>, proxy: &Arc<Proxy>, event: Event) {
        let event = match event {
            Event::EndOfStream => PlayerEvent::EndOfStream,
            Event::EnoughData => PlayerEvent::EnoughData,
            Event::Error(text) => PlayerEvent::Error(text),
            Event::MetadataUpdated(metadata) => {
                let mut local = proxy.local();
                local.duration = metadata.duration;
                // The ranges come only with the next `Buffered`. A page may seek as soon as it
                // has the metadata (issue #1488), and a short clip ends before that message
                // (issue #1270). The GStreamer player's own rule.
                if metadata.is_seekable {
                    let end = metadata
                        .duration
                        .map_or(f64::INFINITY, |duration| duration.as_secs_f64());
                    local.seekable = vec![(0.0, end)];
                }
                drop(local);
                PlayerEvent::MetadataUpdated(metadata)
            },
            Event::DurationChanged(duration) => {
                proxy.local().duration = duration;
                PlayerEvent::DurationChanged(duration)
            },
            Event::NeedData => PlayerEvent::NeedData,
            Event::PositionChanged(position) => PlayerEvent::PositionChanged(position),
            Event::SeekDone(position) => PlayerEvent::SeekDone(position),
            Event::StateChanged(state) => PlayerEvent::StateChanged(state),
            Event::SeekData(offset) => {
                let mut local = proxy.local();
                if std::mem::replace(&mut local.seeking, true) {
                    drop(local);
                    self.refusals.refuse(Some(proxy.number), Reason::NoSuchSeek);
                    self.refused(proxy);
                    return;
                }
                // What waits to be sent is from before the seek, the end of the stream too.
                local.backlog.clear();
                local.end = false;
                drop(local);
                match self.seek_lock(proxy) {
                    Some(lock) => PlayerEvent::SeekData(offset, lock),
                    None => return,
                }
            },
        };
        proxy.tell(event);
    }

    /// The lock that the element unlocks when it has begun the fetch from the new place. A thread
    /// of its own waits for that, because `unlock` waits for an answer.
    fn seek_lock(self: &Arc<Self>, proxy: &Arc<Proxy>) -> Option<SeekLock> {
        let (lock_channel, unlocked) = generic_channel::channel::<SeekLockMsg>()?;
        let connection = self.clone();
        let proxy = proxy.clone();
        thread::Builder::new()
            .name("preck-media seek".to_owned())
            .spawn(move || {
                let answer = unlocked.recv();
                let ok = matches!(answer, Ok((true, _)));
                {
                    let mut local = proxy.local();
                    local.seeking = false;
                    if !local.destroyed {
                        connection.send(ToMedia::SeekAck {
                            player: proxy.number,
                            ok,
                        });
                    }
                }
                if let Ok((_, ack)) = answer {
                    let _ = ack.send(());
                }
            })
            .ok()?;
        Some(SeekLock { lock_channel })
    }
}

/// What the proxy of a player keeps.
struct Local {
    paused: bool,
    can_resume: bool,
    muted: bool,
    volume: f64,
    rate: f64,
    buffered: TimeRanges,
    seekable: TimeRanges,
    duration: Option<Duration>,
    /// Bytes that wait to be sent, in pieces of at most `MAX_PUSH`.
    backlog: VecDeque<Vec<u8>>,
    /// The end of the stream comes after the bytes.
    end: bool,
    /// `PushData` that the media process has not answered.
    in_flight: usize,
    seeking: bool,
    /// Nothing is sent for a player that is destroyed.
    destroyed: bool,
    failed: bool,
}

impl Default for Local {
    fn default() -> Self {
        // The values of the GStreamer player before anything is said to it.
        Local {
            paused: true,
            can_resume: false,
            muted: false,
            volume: 1.0,
            rate: 1.0,
            buffered: Vec::new(),
            seekable: Vec::new(),
            duration: None,
            backlog: VecDeque::new(),
            end: false,
            in_flight: 0,
            seeking: false,
            destroyed: false,
            failed: false,
        }
    }
}

struct Proxy {
    number: u32,
    context: ClientContextId,
    stream_type: StreamType,
    events: GenericCallback<PlayerEvent>,
    renderer: Option<Arc<Mutex<dyn VideoFrameRenderer>>>,
    local: Mutex<Local>,
}

impl Proxy {
    /// As [`Connection::players`], a lock that a panic has poisoned is still taken.
    fn local(&self) -> MutexGuard<'_, Local> {
        self.local.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn tell(&self, event: PlayerEvent) {
        if let Err(error) = self.events.send(event) {
            log::warn!("preck-media: could not tell a media element: {error:?}");
        }
    }

    fn fail(&self, why: &str) {
        {
            let mut local = self.local();
            if std::mem::replace(&mut local.failed, true) {
                return;
            }
            local.backlog.clear();
        }
        self.tell(PlayerEvent::Error(why.to_owned()));
    }

    /// Sends a message about this player, unless it is destroyed.
    fn say(&self, connection: &Connection, message: impl FnOnce(u32) -> ToMedia) {
        let local = self.local();
        if !local.destroyed {
            connection.send(message(self.number));
        }
    }

    /// Stops a player whose bytes cannot reach the media process, and gives its element an
    /// error. It takes the lock on what the proxy keeps.
    fn give_up(&self, connection: &Connection) {
        self.say(connection, |number| ToMedia::Stop { player: number });
        self.fail(NO_REGION);
    }

    /// Sends what may be sent of the bytes that wait. It takes the lock from its caller,
    /// because a player that has to be given up is given up without it.
    fn pump(&self, connection: &Connection, mut local: MutexGuard<'_, Local>) {
        if local.destroyed || local.failed {
            return;
        }
        while local.in_flight < MAX_PUSHES_IN_FLIGHT {
            let Some(data) = local.backlog.pop_front() else {
                break;
            };
            let region = match IpcSharedMemory::try_from_bytes(&data) {
                Ok(region) => region,
                Err(error) => {
                    log::warn!("preck-media: no shared memory for a player's data: {error}");
                    local.backlog.push_front(data);
                    // With something in flight, its `Taken` brings us here again. Without,
                    // nothing may: no further bytes need to come.
                    if local.in_flight == 0 {
                        drop(local);
                        self.give_up(connection);
                    }
                    return;
                },
            };
            local.in_flight += 1;
            connection.send(ToMedia::PushData {
                player: self.number,
                data: region,
                more: !local.backlog.is_empty(),
            });
        }
        if local.backlog.is_empty() && std::mem::take(&mut local.end) {
            connection.send(ToMedia::EndOfStream {
                player: self.number,
            });
        }
    }

    fn draw(&self, width: u32, height: u32, block: &[u8]) {
        let Some(renderer) = &self.renderer else {
            return;
        };
        // A copy, so that the block is free again at once.
        let copy = Arc::new(FrameCopy(Arc::new(block.to_vec())));
        // The dimensions are within `MAX_FRAME_BYTES`, so they fit.
        let Some(frame) = VideoFrame::new(width as i32, height as i32, copy) else {
            return;
        };
        renderer.lock().unwrap().render(frame);
        self.tell(PlayerEvent::VideoFrameUpdated);
    }

    fn set_mute(&self, connection: &Connection, muted: bool) {
        let mut local = self.local();
        if local.muted != muted && !local.destroyed {
            local.muted = muted;
            connection.send(ToMedia::SetMute {
                player: self.number,
                muted,
            });
        }
    }

    fn play(&self, connection: &Connection) {
        let mut local = self.local();
        if local.paused && !local.destroyed {
            local.paused = false;
            local.can_resume = false;
            connection.send(ToMedia::Play {
                player: self.number,
            });
        }
    }

    fn pause(&self, connection: &Connection) {
        let mut local = self.local();
        if !local.paused && !local.destroyed {
            local.paused = true;
            local.can_resume = true;
            connection.send(ToMedia::Pause {
                player: self.number,
            });
        }
    }
}

#[derive(MallocSizeOf)]
struct FrameCopy(#[conditional_malloc_size_of] Arc<Vec<u8>>);

impl Buffer for FrameCopy {
    fn to_vec(&self) -> Option<VideoFrameData> {
        Some(VideoFrameData::Raw(self.0.clone()))
    }
}

/// The player that the media element is given.
struct RemotePlayer {
    connection: Arc<Connection>,
    proxy: Arc<Proxy>,
}

impl MallocSizeOf for RemotePlayer {
    fn size_of(&self, _: &mut MallocSizeOfOps) -> usize {
        0
    }
}

impl Drop for RemotePlayer {
    fn drop(&mut self) {
        // Held until `Destroy` is queued, so that no `Create` that counts on the free place gets
        // in front of it.
        let mut players = self.connection.players();
        let was_live = players.live.remove(&self.proxy.number).is_some();
        let mut local = self.proxy.local();
        local.destroyed = true;
        if was_live {
            self.connection.send(ToMedia::Destroy {
                player: self.proxy.number,
            });
        }
    }
}

impl RemotePlayer {
    /// Whether the media process can still be told something of this player.
    fn usable(&self) -> Result<(), PlayerError> {
        let gone = self.connection.players().gone;
        if gone || self.proxy.local().failed {
            return Err(PlayerError::Backend(GONE.to_owned()));
        }
        Ok(())
    }

    fn say(&self, message: impl FnOnce(u32) -> ToMedia) -> Result<(), PlayerError> {
        self.usable()?;
        self.proxy.say(&self.connection, message);
        Ok(())
    }
}

fn ranges(pairs: &TimeRanges) -> Vec<Range<f64>> {
    pairs.iter().map(|&(start, end)| start..end).collect()
}

impl Player for RemotePlayer {
    fn play(&self) -> Result<(), PlayerError> {
        self.usable()?;
        self.proxy.play(&self.connection);
        Ok(())
    }

    fn pause(&self) -> Result<(), PlayerError> {
        self.usable()?;
        self.proxy.pause(&self.connection);
        Ok(())
    }

    fn paused(&self) -> bool {
        self.proxy.local().paused
    }

    fn can_resume(&self) -> bool {
        self.proxy.local().can_resume
    }

    fn stop(&self) -> Result<(), PlayerError> {
        self.usable()?;
        let mut local = self.proxy.local();
        local.paused = true;
        local.can_resume = false;
        local.duration = None;
        local.backlog.clear();
        local.end = false;
        self.connection.send(ToMedia::Stop {
            player: self.proxy.number,
        });
        Ok(())
    }

    fn seek(&self, time: f64) -> Result<(), PlayerError> {
        if self.proxy.stream_type != StreamType::Seekable {
            return Err(PlayerError::NonSeekableStream);
        }
        let duration = self.proxy.local().duration;
        if !(time.is_finite() && time >= 0.) ||
            duration.is_some_and(|duration| duration.as_secs_f64() < time.floor())
        {
            return Err(PlayerError::SeekOutOfRange);
        }
        self.say(|player| ToMedia::Seek { player, time })
    }

    fn seekable(&self) -> Vec<Range<f64>> {
        ranges(&self.proxy.local().seekable)
    }

    fn set_mute(&self, muted: bool) -> Result<(), PlayerError> {
        self.usable()?;
        self.proxy.set_mute(&self.connection, muted);
        Ok(())
    }

    fn muted(&self) -> bool {
        self.proxy.local().muted
    }

    fn set_volume(&self, volume: f64) -> Result<(), PlayerError> {
        if !(0. ..=1.).contains(&volume) {
            return Err(PlayerError::Backend("no such volume".to_owned()));
        }
        self.usable()?;
        let mut local = self.proxy.local();
        if local.volume != volume {
            local.volume = volume;
            self.connection.send(ToMedia::SetVolume {
                player: self.proxy.number,
                volume,
            });
        }
        Ok(())
    }

    fn volume(&self) -> f64 {
        self.proxy.local().volume
    }

    fn set_input_size(&self, size: u64) -> Result<(), PlayerError> {
        if i64::try_from(size).is_err() {
            return Err(PlayerError::Backend("no such size".to_owned()));
        }
        self.say(|player| ToMedia::SetInputSize { player, size })
    }

    fn set_seekable(&self, seekable: bool) -> Result<(), PlayerError> {
        self.say(|player| ToMedia::SetSeekable { player, seekable })
    }

    fn set_download_buffering_enabled(&self, _: bool) -> Result<(), PlayerError> {
        self.say(|player| ToMedia::SetDownloadBuffering { player })
    }

    fn set_playback_rate(&self, rate: f64) -> Result<(), PlayerError> {
        if self.proxy.stream_type != StreamType::Seekable {
            return Err(PlayerError::NonSeekableStream);
        }
        if !rate.is_finite() {
            return Err(PlayerError::Backend("no such rate".to_owned()));
        }
        self.usable()?;
        let mut local = self.proxy.local();
        if local.rate != rate {
            local.rate = rate;
            self.connection.send(ToMedia::SetPlaybackRate {
                player: self.proxy.number,
                rate,
            });
        }
        Ok(())
    }

    fn playback_rate(&self) -> f64 {
        self.proxy.local().rate
    }

    /// The bytes wait here while the media process has not taken what it was sent, and
    /// `EnoughData` of its player tells the element to stop. The element drops what is refused,
    /// so bytes are refused only when [`MAX_BACKLOG`] of them would wait: a media process that
    /// holds its answers back, or a paused live stream, does not make this process hold the whole
    /// stream.
    fn push_data(&self, data: Vec<u8>) -> Result<(), PlayerError> {
        self.usable()?;
        let mut local = self.proxy.local();
        // What comes between the order to seek and the new fetch is from the old place.
        if local.seeking {
            return Ok(());
        }
        // One piece that is larger than the bound is taken when nothing waits: refused, it would
        // be refused every time.
        let waiting: usize = local.backlog.iter().map(Vec::len).sum();
        if waiting > 0 && waiting + data.len() > MAX_BACKLOG {
            return Err(PlayerError::EnoughData);
        }
        let mut rest = &data[..];
        // Small pieces are put together, so that few are in flight.
        if let Some(last) = local.backlog.back_mut() {
            let (head, tail) = rest.split_at(rest.len().min(MAX_PUSH - last.len()));
            last.extend_from_slice(head);
            rest = tail;
        }
        for piece in rest.chunks(MAX_PUSH) {
            local.backlog.push_back(piece.to_vec());
        }
        self.proxy.pump(&self.connection, local);
        Ok(())
    }

    fn end_of_stream(&self) -> Result<(), PlayerError> {
        self.usable()?;
        let mut local = self.proxy.local();
        if !local.seeking {
            local.end = true;
            self.proxy.pump(&self.connection, local);
        }
        Ok(())
    }

    fn buffered(&self) -> Vec<Range<f64>> {
        ranges(&self.proxy.local().buffered)
    }

    /// `getUserMedia` and WebRTC are not in this step.
    fn set_stream(&self, _: &MediaStreamId, _: bool) -> Result<(), PlayerError> {
        Err(PlayerError::SetStreamFailed)
    }

    fn render_use_gl(&self) -> bool {
        false
    }

    /// `push_data` keeps the bytes that the media process has no room for.
    fn has_room(&self) -> bool {
        true
    }

    fn set_audio_track(&self, index: i32, enabled: bool) -> Result<(), PlayerError> {
        if index < 0 {
            return Err(PlayerError::SetTrackFailed);
        }
        self.say(|player| ToMedia::SetAudioTrack {
            player,
            index,
            enabled,
        })
    }

    fn set_video_track(&self, index: i32, enabled: bool) -> Result<(), PlayerError> {
        if index < 0 {
            return Err(PlayerError::SetTrackFailed);
        }
        self.say(|player| ToMedia::SetVideoTrack {
            player,
            index,
            enabled,
        })
    }
}

impl MediaInstance for RemotePlayer {
    fn get_id(&self) -> usize {
        self.proxy.number as usize
    }

    fn mute(&self, muted: bool) -> Result<(), MediaInstanceError> {
        self.set_mute(muted).map_err(|_| MediaInstanceError)
    }

    fn suspend(&self) -> Result<(), MediaInstanceError> {
        self.pause().map_err(|_| MediaInstanceError)
    }

    fn resume(&self) -> Result<(), MediaInstanceError> {
        if !self.can_resume() {
            return Ok(());
        }
        self.play().map_err(|_| MediaInstanceError)
    }
}

/// The media backend of a content process that has a media process. What is not the playing of a
/// media element (Web Audio, streams, WebRTC, capture) is the `fallback`'s, which in a content
/// process is the backend that decodes nothing.
pub struct RemoteBackend {
    /// The connections by the page that each is for: empty until the first player of a backend
    /// that starts its media processes itself. A given connection is for every page (`None`).
    connections: Mutex<HashMap<Option<ClientContextId>, Arc<Connection>>>,
    /// Who starts a media process when one is needed. Without it there is one, which is given.
    starter: Option<Arc<dyn Starter>>,
    refusals: Arc<Refusals>,
    /// The number of the next player, of whichever process.
    next: AtomicU32,
    types: TypeTable,
    fallback: Box<dyn Backend>,
    timeouts: Timeouts,
}

impl RemoteBackend {
    /// A backend for a media process that is there already. When it is lost, it is not replaced.
    pub fn new(
        to_media: IpcSender<ToMedia>,
        from_media: IpcReceiver<FromMedia>,
        types: TypeTable,
        fallback: Box<dyn Backend>,
        timeouts: Timeouts,
    ) -> Result<Self, std::io::Error> {
        let refusals = Arc::<Refusals>::default();
        let link = Link::Given((to_media, from_media));
        let connection = Connection::open(link, refusals.clone(), timeouts);
        Ok(RemoteBackend {
            connections: Mutex::new(HashMap::from([(None, connection)])),
            starter: None,
            refusals,
            next: AtomicU32::new(1),
            types,
            fallback,
            timeouts,
        })
    }

    /// A backend that has `starter` start a media process for each page at its first player,
    /// and another one at the first player after that process is lost. The page is the one that
    /// [`Backend::create_player_of_page`] names.
    pub fn starting(
        starter: Arc<dyn Starter>,
        types: TypeTable,
        fallback: Box<dyn Backend>,
        timeouts: Timeouts,
    ) -> Self {
        RemoteBackend {
            connections: Default::default(),
            starter: Some(starter),
            refusals: Arc::default(),
            next: AtomicU32::new(1),
            types,
            fallback,
            timeouts,
        }
    }

    /// The messages of the media processes that were refused.
    pub fn refusals(&self) -> Arc<Refusals> {
        self.refusals.clone()
    }

    fn connections(&self) -> MutexGuard<'_, HashMap<Option<ClientContextId>, Arc<Connection>>> {
        self.connections
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// The connection for a new player of `page`. Where a media process can be started and the
    /// page has none that works, it is a new one. Lost ones are dropped then, those of pages that
    /// are closed among them: each holds its threads.
    fn connection(&self, page: ClientContextId) -> Arc<Connection> {
        let mut connections = self.connections();
        let key = self.starter.is_some().then_some(page);
        if let Some(connection) = connections.get(&key) &&
            (self.starter.is_none() || !connection.players().gone)
        {
            return connection.clone();
        }
        let starter = self.starter.clone().expect("`new` sets the connection");
        let link = Link::Started(starter, page);
        let connection = Connection::open(link, self.refusals.clone(), self.timeouts);
        connections.retain(|_, connection| !connection.players().gone);
        connections.insert(key, connection.clone());
        connection
    }

    /// Every player, with its connection.
    fn proxies(&self) -> Vec<(Arc<Connection>, Arc<Proxy>)> {
        let connections: Vec<_> = self.connections().values().cloned().collect();
        connections
            .into_iter()
            .flat_map(|connection| {
                let proxies = connection.proxies();
                proxies
                    .into_iter()
                    .map(move |proxy| (connection.clone(), proxy))
            })
            .collect()
    }
}

/// The writer's thread: has the media process started if it is not there, then sends it what is
/// queued.
fn write(connection: Weak<Connection>, link: Link, queued: Receiver<ToMedia>) {
    // A panic of `start` loses the connection, as every other end of this thread does.
    let _lose = LoseOnExit(connection.clone());
    let channels = match link {
        Link::Given(channels) => Some(channels),
        Link::Started(starter, page) => starter.start(page),
    };
    let Some((to_media, from_media)) = channels else {
        log::warn!("preck-media: no media process could be started");
        return;
    };
    let Some(connected) = connection.upgrade() else {
        return;
    };
    connected.started.store(true, Ordering::SeqCst);
    if let Err(error) = thread::Builder::new()
        .name("preck-media reader".to_owned())
        .spawn(move || read(connection, from_media))
    {
        log::warn!("preck-media: no thread to read the media process with: {error}");
        return;
    }
    let _ = connected.watchdog.send(Wake::Connected);
    drop(connected);
    for message in queued {
        // The one message that carries a region, which sending it copies.
        let pushed = match &message {
            ToMedia::PushData { player, .. } => Some(*player),
            _ => None,
        };
        match (to_media.send(message), pushed) {
            (Ok(()), _) => {},
            // The copy could not be made: nothing was written and the channel goes on, but
            // the player's stream now has a piece missing.
            (Err(IpcError::SerializationError(error)), Some(number)) => {
                log::warn!("preck-media: a player's data could not be sent: {error}");
                if let Some(connection) = _lose.0.upgrade() &&
                    let Some(proxy) = connection.proxy(number)
                {
                    proxy.give_up(&connection);
                }
            },
            (Err(_), _) => break,
        }
    }
}

/// Gives every player its error when it is dropped, which a panic of the thread that holds it
/// does too.
struct LoseOnExit(Weak<Connection>);

impl Drop for LoseOnExit {
    fn drop(&mut self) {
        if let Some(connection) = self.0.upgrade() {
            connection.lose();
        }
    }
}

/// The reader's thread: takes what the media process says. It sleeps until there is something
/// to take.
fn read(connection: Weak<Connection>, from_media: IpcReceiver<FromMedia>) {
    // However this thread ends, nothing more will be heard of the media process.
    let _lose = LoseOnExit(connection.clone());
    loop {
        let message = from_media.recv();
        // Nobody uses the connection any more.
        let Some(connection) = connection.upgrade() else {
            return;
        };
        match message {
            Ok(FromMedia::Pong) => {
                let _ = connection.watchdog.send(Wake::Pong);
            },
            Ok(message) => connection.receive(message),
            // Among them a message whose block of memory the channel would not take, because
            // its sender could still shrink it.
            Err(IpcError::SerializationError(error)) => {
                connection.refusals.refuse(None, error);
                return;
            },
            Err(_) => return,
        }
    }
}

/// The watchdog's thread: asks the media process whether it is there, and notices when it does
/// not answer. With no player it asks nothing and sleeps.
fn watch(connection: Weak<Connection>, woken: Receiver<Wake>, timeouts: Timeouts) {
    let _lose = LoseOnExit(connection.clone());
    let mut asked: Option<Instant> = None;
    let mut last_ping = Instant::now();
    // The time that a process takes to start is not time in which it does not answer.
    let mut connected = false;
    loop {
        // The connection is not held while this sleeps: dropping it ends the sleep.
        let wait = {
            let Some(connection) = connection.upgrade() else {
                return;
            };
            let players = connection.players();
            match asked {
                Some(since) => Some(timeouts.answer_within.saturating_sub(since.elapsed())),
                None if !connected || players.gone || players.live.is_empty() => None,
                None => Some(timeouts.ping_every.saturating_sub(last_ping.elapsed())),
            }
        };
        let wake = match wait {
            Some(wait) => woken.recv_timeout(wait),
            None => woken.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        match wake {
            Ok(Wake::Connected) => connected = true,
            Ok(Wake::Player) => {},
            Ok(Wake::Pong) => asked = None,
            Err(RecvTimeoutError::Disconnected) => return,
            Err(RecvTimeoutError::Timeout) => {
                let Some(connection) = connection.upgrade() else {
                    return;
                };
                if asked.is_some() {
                    log::warn!("preck-media: the media process does not answer");
                    return;
                }
                connection.send(ToMedia::Ping);
                last_ping = Instant::now();
                asked = Some(last_ping);
            },
        }
    }
}

impl Backend for RemoteBackend {
    /// The context is taken as the page.
    fn create_player(
        &self,
        context: &ClientContextId,
        stream_type: StreamType,
        events: GenericCallback<PlayerEvent>,
        renderer: Option<Arc<Mutex<dyn VideoFrameRenderer>>>,
        audio_renderer: Option<Arc<Mutex<dyn AudioRenderer>>>,
        gl_context: Box<dyn PlayerGLContext>,
    ) -> Arc<Mutex<dyn Player>> {
        self.create_player_of_page(
            context,
            context,
            stream_type,
            events,
            renderer,
            audio_renderer,
            gl_context,
        )
    }

    fn create_player_of_page(
        &self,
        page: &ClientContextId,
        context: &ClientContextId,
        stream_type: StreamType,
        events: GenericCallback<PlayerEvent>,
        renderer: Option<Arc<Mutex<dyn VideoFrameRenderer>>>,
        // A media element that feeds a Web Audio graph comes with step 3.
        _: Option<Arc<Mutex<dyn AudioRenderer>>>,
        _: Box<dyn PlayerGLContext>,
    ) -> Arc<Mutex<dyn Player>> {
        let number = self.next.fetch_add(1, Ordering::Relaxed);
        let video = renderer.is_some();
        let proxy = Arc::new(Proxy {
            number,
            context: *context,
            stream_type,
            events,
            renderer,
            local: Default::default(),
        });
        let connection = self.connection(*page);
        let refused = {
            let mut players = connection.players();
            if players.gone {
                Some(GONE)
            } else if players.live.len() >= MAX_PLAYERS {
                Some("too many media players")
            } else {
                players.live.insert(number, Arc::downgrade(&proxy));
                connection.send(ToMedia::Create {
                    player: number,
                    stream_type,
                    video,
                });
                let _ = connection.watchdog.send(Wake::Player);
                None
            }
        };
        if let Some(why) = refused {
            proxy.fail(why);
        }
        Arc::new(Mutex::new(RemotePlayer { connection, proxy }))
    }

    fn can_play_type(&self, media_type: &str) -> SupportsMediaType {
        self.types.can_play_type(media_type)
    }

    fn mute(&self, context: &ClientContextId, muted: bool) {
        for (connection, proxy) in self.proxies() {
            if proxy.context == *context {
                proxy.set_mute(&connection, muted);
            }
        }
        self.fallback.mute(context, muted);
    }

    fn suspend(&self, context: &ClientContextId) {
        for (connection, proxy) in self.proxies() {
            if proxy.context == *context {
                proxy.pause(&connection);
            }
        }
        self.fallback.suspend(context);
    }

    fn resume(&self, context: &ClientContextId) {
        for (connection, proxy) in self.proxies() {
            if proxy.context == *context && proxy.local().can_resume {
                proxy.play(&connection);
            }
        }
        self.fallback.resume(context);
    }

    fn create_audiostream(&self) -> MediaStreamId {
        self.fallback.create_audiostream()
    }

    fn create_videostream(&self) -> MediaStreamId {
        self.fallback.create_videostream()
    }

    fn create_stream_output(&self) -> Box<dyn MediaOutput> {
        self.fallback.create_stream_output()
    }

    fn create_stream_and_socket(
        &self,
        ty: MediaStreamType,
    ) -> (Box<dyn MediaSocket>, MediaStreamId) {
        self.fallback.create_stream_and_socket(ty)
    }

    fn create_audioinput_stream(&self, set: MediaTrackConstraintSet) -> Option<MediaStreamId> {
        self.fallback.create_audioinput_stream(set)
    }

    fn create_videoinput_stream(&self, set: MediaTrackConstraintSet) -> Option<MediaStreamId> {
        self.fallback.create_videoinput_stream(set)
    }

    fn create_audio_context(
        &self,
        id: &ClientContextId,
        options: servo_media::audio::context::AudioContextOptions,
    ) -> Result<
        Arc<Mutex<servo_media::audio::context::AudioContext>>,
        servo_media::audio::sink::AudioSinkError,
    > {
        self.fallback.create_audio_context(id, options)
    }

    fn create_webrtc(
        &self,
        signaller: Box<dyn servo_media::webrtc::WebRtcSignaller>,
    ) -> servo_media::webrtc::WebRtcController {
        self.fallback.create_webrtc(signaller)
    }

    fn supports_webrtc(&self) -> bool {
        false
    }

    fn get_device_monitor(&self) -> Box<dyn MediaDeviceMonitor> {
        self.fallback.get_device_monitor()
    }
}
