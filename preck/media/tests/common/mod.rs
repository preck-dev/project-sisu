// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A media library that only pretends, and what the tests need around it.

#![allow(dead_code, reason = "each test program uses a part of this")]

use std::ops::Range;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use ipc_channel::ipc::{self, IpcReceiver, IpcSender};
use malloc_size_of::{MallocSizeOf, MallocSizeOfOps};
use malloc_size_of_derive::MallocSizeOf;
use preck_media::{FromMedia, Refusals, RemoteBackend, Timeouts, ToMedia, TypeTable, serve};
use servo_base::generic_channel::{self, GenericCallback};
use servo_media::{Backend, MediaInstanceError, SupportsMediaType};
use servo_media_dummy::DummyBackend;
use servo_media_player::audio::AudioRenderer;
use servo_media_player::context::{GlApi, GlContext, NativeDisplay, PlayerGLContext};
use servo_media_player::metadata::Metadata;
use servo_media_player::video::{Buffer, VideoFrame, VideoFrameData, VideoFrameRenderer};
use servo_media_player::{
    PlaybackState, Player, PlayerError, PlayerEvent, SeekLock, SeekLockMsg, StreamType,
};
use servo_media_streams::capture::MediaTrackConstraintSet;
use servo_media_streams::device_monitor::MediaDeviceMonitor;
use servo_media_streams::registry::MediaStreamId;
use servo_media_streams::{MediaOutput, MediaSocket, MediaStreamType};
use servo_media_traits::{ClientContextId, MediaInstance};

pub const PATIENCE: Duration = Duration::from_secs(10);

/// Waits until something is so.
pub fn until(what: &str, mut so: impl FnMut() -> bool) {
    let start = Instant::now();
    while !so() {
        assert!(start.elapsed() < PATIENCE, "waited in vain: {what}");
        thread::sleep(Duration::from_millis(2));
    }
}

pub struct NoGl;

impl PlayerGLContext for NoGl {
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

#[derive(MallocSizeOf)]
struct Pixels(#[conditional_malloc_size_of] Arc<Vec<u8>>);

impl Buffer for Pixels {
    fn to_vec(&self) -> Option<VideoFrameData> {
        Some(VideoFrameData::Raw(self.0.clone()))
    }
}

/// A frame whose every byte is `value`.
pub fn frame(width: i32, height: i32, value: u8) -> VideoFrame {
    frame_of_length(width, height, width as usize * height as usize * 4, value)
}

/// A frame with `bytes` bytes of data, whatever its dimensions say.
pub fn frame_of_length(width: i32, height: i32, bytes: usize, value: u8) -> VideoFrame {
    VideoFrame::new(
        width,
        height,
        Arc::new(Pixels(Arc::new(vec![value; bytes]))),
    )
    .unwrap()
}

/// One pretended player, as the test sees it.
pub struct Handle {
    pub stream_type: StreamType,
    events: GenericCallback<PlayerEvent>,
    pub renderer: Option<Arc<Mutex<dyn VideoFrameRenderer>>>,
    /// What was asked of it, in order.
    pub asked: Mutex<Vec<String>>,
    pub received: Mutex<Vec<u8>>,
    /// It takes no bytes while this is set.
    pub full: AtomicBool,
    /// It draws no frame for the bytes it takes. A frame brings a `FrameDone` back to the server.
    pub no_frames: AtomicBool,
    /// `play` takes this many milliseconds.
    pub play_takes: AtomicU64,
    pub ended: AtomicBool,
    pub dropped: AtomicBool,
    /// Between the order to seek and the player having heard the answer.
    pub seeking: AtomicBool,
    /// Bytes or the end came in that time: a real player drops them.
    pub early: AtomicBool,
    /// The player takes this many milliseconds to take the answer to a seek.
    pub seek_takes: AtomicU64,
    /// The player never says that it has finished with a seek.
    pub seek_breaks: AtomicBool,
    /// What it says is buffered and seekable, if not the usual.
    pub ranges: Mutex<Option<Vec<Range<f64>>>>,
    pub pushes: AtomicUsize,
    /// The pieces that `push_data` was given, taken or not.
    pub offers: AtomicUsize,
    pub unlocked: Mutex<Option<bool>>,
}

impl Handle {
    pub fn tell(&self, event: PlayerEvent) {
        self.events.send(event).unwrap();
    }

    pub fn draw(&self, frame: VideoFrame) {
        self.renderer
            .as_ref()
            .unwrap()
            .lock()
            .unwrap()
            .render(frame);
    }

    pub fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }

    fn note(&self, what: impl Into<String>) {
        self.asked.lock().unwrap().push(what.into());
    }
}

pub struct PretendPlayer(pub Arc<Handle>);

impl Drop for PretendPlayer {
    fn drop(&mut self) {
        self.0.dropped.store(true, Ordering::SeqCst);
    }
}

impl MallocSizeOf for PretendPlayer {
    fn size_of(&self, _: &mut MallocSizeOfOps) -> usize {
        0
    }
}

impl MediaInstance for PretendPlayer {
    fn get_id(&self) -> usize {
        0
    }
    fn mute(&self, _: bool) -> Result<(), MediaInstanceError> {
        Ok(())
    }
    fn suspend(&self) -> Result<(), MediaInstanceError> {
        Ok(())
    }
    fn resume(&self) -> Result<(), MediaInstanceError> {
        Ok(())
    }
}

impl Player for PretendPlayer {
    fn play(&self) -> Result<(), PlayerError> {
        thread::sleep(Duration::from_millis(
            self.0.play_takes.load(Ordering::SeqCst),
        ));
        self.0.note("play");
        self.0
            .tell(PlayerEvent::StateChanged(PlaybackState::Playing));
        Ok(())
    }
    fn pause(&self) -> Result<(), PlayerError> {
        self.0.note("pause");
        Ok(())
    }
    fn paused(&self) -> bool {
        unreachable!("the proxy answers")
    }
    fn can_resume(&self) -> bool {
        unreachable!("the proxy answers")
    }
    fn stop(&self) -> Result<(), PlayerError> {
        self.0.note("stop");
        Ok(())
    }
    fn seek(&self, time: f64) -> Result<(), PlayerError> {
        self.0.note(format!("seek {time}"));
        // As the GStreamer player: a thread of its own asks for the data and waits.
        let handle = self.0.clone();
        thread::spawn(move || {
            let (lock_channel, unlocked) = generic_channel::channel::<SeekLockMsg>().unwrap();
            handle.seeking.store(true, Ordering::SeqCst);
            handle.tell(PlayerEvent::SeekData(1000, SeekLock { lock_channel }));
            let Ok((ok, ack)) = unlocked.recv() else {
                return;
            };
            thread::sleep(Duration::from_millis(
                handle.seek_takes.load(Ordering::SeqCst),
            ));
            handle.seeking.store(false, Ordering::SeqCst);
            if handle.seek_breaks.load(Ordering::SeqCst) {
                // `unlock` panics.
                drop(ack);
                return;
            }
            *handle.unlocked.lock().unwrap() = Some(ok);
            ack.send(()).unwrap();
            handle.tell(PlayerEvent::SeekDone(time));
        });
        Ok(())
    }
    fn seekable(&self) -> Vec<Range<f64>> {
        self.0
            .ranges
            .lock()
            .unwrap()
            .clone()
            .unwrap_or_else(|| vec![0.0..10.0])
    }
    fn set_mute(&self, muted: bool) -> Result<(), PlayerError> {
        self.0.note(format!("mute {muted}"));
        Ok(())
    }
    fn muted(&self) -> bool {
        unreachable!("the proxy answers")
    }
    fn set_volume(&self, volume: f64) -> Result<(), PlayerError> {
        self.0.note(format!("volume {volume}"));
        Ok(())
    }
    fn volume(&self) -> f64 {
        unreachable!("the proxy answers")
    }
    fn set_input_size(&self, size: u64) -> Result<(), PlayerError> {
        self.0.note(format!("size {size}"));
        Ok(())
    }
    fn set_seekable(&self, seekable: bool) -> Result<(), PlayerError> {
        self.0.note(format!("seekable {seekable}"));
        Ok(())
    }
    fn set_download_buffering_enabled(&self, enabled: bool) -> Result<(), PlayerError> {
        self.0.note(format!("download {enabled}"));
        Ok(())
    }
    fn set_playback_rate(&self, rate: f64) -> Result<(), PlayerError> {
        self.0.note(format!("rate {rate}"));
        Ok(())
    }
    fn playback_rate(&self) -> f64 {
        unreachable!("the proxy answers")
    }
    fn push_data(&self, data: Vec<u8>) -> Result<(), PlayerError> {
        let handle = &self.0;
        handle.offers.fetch_add(1, Ordering::SeqCst);
        if handle.full.load(Ordering::SeqCst) {
            return Err(PlayerError::EnoughData);
        }
        if handle.seeking.load(Ordering::SeqCst) {
            handle.early.store(true, Ordering::SeqCst);
        }
        let number = handle.pushes.fetch_add(1, Ordering::SeqCst) + 1;
        handle.received.lock().unwrap().extend_from_slice(&data);
        if number == 1 {
            let duration = Some(Duration::from_secs(10));
            handle.tell(PlayerEvent::MetadataUpdated(Metadata {
                duration,
                width: 2,
                height: 2,
                format: "pretend".to_owned(),
                is_seekable: true,
                video_tracks: vec!["v".to_owned()],
                audio_tracks: vec![],
                is_live: false,
                title: None,
            }));
            handle.tell(PlayerEvent::DurationChanged(duration));
        }
        handle.tell(PlayerEvent::PositionChanged(number as f64));
        if handle.renderer.is_some() && !handle.no_frames.load(Ordering::SeqCst) {
            handle.draw(frame(2, 2, number as u8));
            // As the GStreamer player says after a frame.
            handle.tell(PlayerEvent::VideoFrameUpdated);
        }
        Ok(())
    }
    fn end_of_stream(&self) -> Result<(), PlayerError> {
        if self.0.seeking.load(Ordering::SeqCst) {
            self.0.early.store(true, Ordering::SeqCst);
        }
        self.0.ended.store(true, Ordering::SeqCst);
        self.0.tell(PlayerEvent::EndOfStream);
        Ok(())
    }
    fn buffered(&self) -> Vec<Range<f64>> {
        if let Some(ranges) = self.0.ranges.lock().unwrap().clone() {
            return ranges;
        }
        let received = self.0.received.lock().unwrap().len();
        vec![0.0..received as f64]
    }
    fn set_stream(&self, _: &MediaStreamId, _: bool) -> Result<(), PlayerError> {
        unreachable!("the proxy refuses it")
    }
    fn render_use_gl(&self) -> bool {
        false
    }
    fn has_room(&self) -> bool {
        !self.0.full.load(Ordering::SeqCst)
    }
    fn set_audio_track(&self, index: i32, enabled: bool) -> Result<(), PlayerError> {
        self.0.note(format!("audio track {index} {enabled}"));
        Ok(())
    }
    fn set_video_track(&self, index: i32, enabled: bool) -> Result<(), PlayerError> {
        self.0.note(format!("video track {index} {enabled}"));
        Ok(())
    }
}

/// The players that the pretended library has made.
#[derive(Clone, Default)]
pub struct World(Arc<Mutex<Vec<Arc<Handle>>>>);

impl World {
    pub fn count(&self) -> usize {
        self.0.lock().unwrap().len()
    }

    pub fn player(&self, index: usize) -> Arc<Handle> {
        until("a player", || self.count() > index);
        self.0.lock().unwrap()[index].clone()
    }
}

pub struct PretendBackend(pub World);

impl Backend for PretendBackend {
    fn create_player(
        &self,
        _: &ClientContextId,
        stream_type: StreamType,
        events: GenericCallback<PlayerEvent>,
        renderer: Option<Arc<Mutex<dyn VideoFrameRenderer>>>,
        _: Option<Arc<Mutex<dyn AudioRenderer>>>,
        _: Box<dyn PlayerGLContext>,
    ) -> Arc<Mutex<dyn Player>> {
        let handle = Arc::new(Handle {
            stream_type,
            events,
            renderer,
            asked: Default::default(),
            received: Default::default(),
            full: Default::default(),
            no_frames: Default::default(),
            play_takes: Default::default(),
            ended: Default::default(),
            dropped: Default::default(),
            seeking: Default::default(),
            early: Default::default(),
            seek_takes: Default::default(),
            seek_breaks: Default::default(),
            ranges: Default::default(),
            pushes: Default::default(),
            offers: Default::default(),
            unlocked: Default::default(),
        });
        self.0.0.lock().unwrap().push(handle.clone());
        Arc::new(Mutex::new(PretendPlayer(handle)))
    }
    fn create_audiostream(&self) -> MediaStreamId {
        unreachable!()
    }
    fn create_videostream(&self) -> MediaStreamId {
        unreachable!()
    }
    fn create_stream_output(&self) -> Box<dyn MediaOutput> {
        unreachable!()
    }
    fn create_stream_and_socket(
        &self,
        _: MediaStreamType,
    ) -> (Box<dyn MediaSocket>, MediaStreamId) {
        unreachable!()
    }
    fn create_audioinput_stream(&self, _: MediaTrackConstraintSet) -> Option<MediaStreamId> {
        unreachable!()
    }
    fn create_videoinput_stream(&self, _: MediaTrackConstraintSet) -> Option<MediaStreamId> {
        unreachable!()
    }
    fn create_audio_context(
        &self,
        _: &ClientContextId,
        _: servo_media::audio::context::AudioContextOptions,
    ) -> Result<
        Arc<Mutex<servo_media::audio::context::AudioContext>>,
        servo_media::audio::sink::AudioSinkError,
    > {
        unreachable!()
    }
    fn create_webrtc(
        &self,
        _: Box<dyn servo_media::webrtc::WebRtcSignaller>,
    ) -> servo_media::webrtc::WebRtcController {
        unreachable!()
    }
    fn can_play_type(&self, _: &str) -> SupportsMediaType {
        unreachable!()
    }
    fn get_device_monitor(&self) -> Box<dyn MediaDeviceMonitor> {
        unreachable!()
    }
}

/// The server, on a thread of its own, with the two ends that a content process has.
pub fn server() -> (
    IpcSender<ToMedia>,
    IpcReceiver<FromMedia>,
    World,
    Arc<Refusals>,
    thread::JoinHandle<()>,
) {
    let (to_media, from_content) = ipc::channel().unwrap();
    let (to_content, from_media) = ipc::channel().unwrap();
    let world = World::default();
    let refusals = Arc::new(Refusals::default());
    let backend = PretendBackend(world.clone());
    let count = refusals.clone();
    let thread = thread::spawn(move || serve(&backend, from_content, to_content, count));
    (to_media, from_media, world, refusals, thread)
}

pub fn types() -> TypeTable {
    TypeTable {
        containers: vec!["video/webm".to_owned()],
        codecs: vec!["vp9".to_owned(), "avc1*".to_owned()],
    }
}

pub fn remote(
    to_media: IpcSender<ToMedia>,
    from_media: IpcReceiver<FromMedia>,
    timeouts: Timeouts,
) -> RemoteBackend {
    RemoteBackend::new(
        to_media,
        from_media,
        types(),
        Box::new(DummyBackend),
        timeouts,
    )
    .unwrap()
}

/// Timeouts that a test which is not about them does not reach.
pub fn patient() -> Timeouts {
    Timeouts {
        ping_every: Duration::from_millis(50),
        answer_within: Duration::from_secs(60),
    }
}

/// A media element, as far as the backend knows one.
pub struct Element {
    pub player: Arc<Mutex<dyn Player>>,
    pub events: Receiver<PlayerEvent>,
    /// Width, height and first byte of every frame drawn.
    pub frames: Arc<Mutex<Vec<(i32, i32, u8)>>>,
}

#[derive(MallocSizeOf)]
struct Screen(#[ignore_malloc_size_of = "a test"] Arc<Mutex<Vec<(i32, i32, u8)>>>);

impl VideoFrameRenderer for Screen {
    fn render(&mut self, frame: VideoFrame) {
        self.0
            .lock()
            .unwrap()
            .push((frame.get_width(), frame.get_height(), frame.get_data()[0]));
    }
}

impl Element {
    pub fn new(backend: &dyn Backend, context: u32, stream_type: StreamType) -> Element {
        Element::of_page(backend, context, context, stream_type)
    }

    /// An element of the document `context`, which the page `page` shows.
    pub fn of_page(
        backend: &dyn Backend,
        page: u32,
        context: u32,
        stream_type: StreamType,
    ) -> Element {
        let (sender, events) = mpsc::channel();
        let callback = GenericCallback::new(move |event| {
            let _ = sender.send(event.unwrap());
        })
        .unwrap();
        let frames = Arc::new(Mutex::new(Vec::new()));
        let player = backend.create_player_of_page(
            &ClientContextId::build(page, 1),
            &ClientContextId::build(context, 1),
            stream_type,
            callback,
            Some(Arc::new(Mutex::new(Screen(frames.clone())))),
            None,
            Box::new(NoGl),
        );
        Element {
            player,
            events,
            frames,
        }
    }

    /// Waits for an event that `wanted` accepts, and returns all that came up to it.
    pub fn wait_for(&self, what: &str, wanted: impl Fn(&PlayerEvent) -> bool) -> Vec<PlayerEvent> {
        let mut seen = Vec::new();
        loop {
            let event = self
                .events
                .recv_timeout(PATIENCE)
                .unwrap_or_else(|_| panic!("no {what}; seen {seen:?}"));
            let found = wanted(&event);
            seen.push(event);
            if found {
                return seen;
            }
        }
    }

    pub fn wait_for_error(&self) -> String {
        match self
            .wait_for("error", |event| matches!(event, PlayerEvent::Error(_)))
            .pop()
        {
            Some(PlayerEvent::Error(why)) => why,
            _ => unreachable!(),
        }
    }
}
