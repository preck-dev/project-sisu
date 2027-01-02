/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, Once};
use std::{thread, time};

use byte_slice_cast::AsSliceOf;
use glib;
use glib::prelude::*;
use gstreamer;
use gstreamer_app;
use gstreamer_play;
use gstreamer_play::prelude::*;
use malloc_size_of::MallocSizeOf;
use malloc_size_of_derive::MallocSizeOf;
use servo_base::generic_channel::{self, GenericCallback, GenericReceiver, TryReceiveError};
use servo_media::MediaInstanceError;
use servo_media_player::audio::AudioRenderer;
use servo_media_player::context::PlayerGLContext;
use servo_media_player::metadata::Metadata;
use servo_media_player::video::VideoFrameRenderer;
use servo_media_player::{
    PlaybackState, Player, PlayerError, PlayerEvent, SeekLock, SeekLockMsg, StreamType,
};
use servo_media_streams::registry::{MediaStreamId, get_stream};
use servo_media_traits::{BackendMsg, ClientContextId, MediaInstance};

use super::BACKEND_BASE_TIME;
use crate::media_stream::GStreamerMediaStream;
use crate::media_stream_source::{ServoMediaStreamSrc, register_servo_media_stream_src};
use crate::render::GStreamerRender;
use crate::source::{ServoSrc, register_servo_src};
use crate::track_choice::TrackChoice;

const DEFAULT_MUTED: bool = false;
const DEFAULT_PAUSED: bool = true;
const DEFAULT_CAN_RESUME: bool = false;
const DEFAULT_PLAYBACK_RATE: f64 = 1.0;
const DEFAULT_VOLUME: f64 = 1.0;
const DEFAULT_TIME_RANGES: Vec<Range<f64>> = vec![];

const MAX_BUFFER_SIZE: i32 = 500 * 1024 * 1024;

/// How long the thread that drops a player waits for GstPlay to end.
const DISPOSE_PATIENCE: time::Duration = time::Duration::from_secs(1);
/// How often a player that is left behind is told to flush, once in each [`DISPOSE_PATIENCE`].
const RELEASE_ATTEMPTS: u32 = 10;

/// How often a `seek_data` that waits for the script thread looks whether its
/// player is being dropped.
const SEEK_POLL: time::Duration = time::Duration::from_millis(10);

/// How long the position of a playing stream may stand at its end before the end is
/// taken for lost. See `end_is_lost`.
const LOST_END_PATIENCE: time::Duration = time::Duration::from_secs(1);

/// How far before the duration a stream that has lost its end can stand.
const LOST_END_MARGIN: gstreamer::ClockTime = gstreamer::ClockTime::from_mseconds(100);

fn is_near_the_end(position: gstreamer::ClockTime, duration: gstreamer::ClockTime) -> bool {
    position.saturating_add(LOST_END_MARGIN) >= duration
}

/// GStreamer now and then does not pass the end of a small file on to its sinks. The
/// pipeline then stays playing with its position at the end, and no end of the stream is
/// reported (GStreamer 1.24, issue #1455).
///
/// Tells from two looks at the position, `LOST_END_PATIENCE` apart, whether that happened.
/// `input_ended` says that the pipeline has been given the end of the stream.
#[expect(clippy::fn_params_excessive_bools)]
fn end_is_lost(
    input_ended: bool,
    playing: bool,
    before: gstreamer::ClockTime,
    now: Option<gstreamer::ClockTime>,
    duration: gstreamer::ClockTime,
) -> bool {
    input_ended && playing && now == Some(before) && is_near_the_end(before, duration)
}

/// Looks at `pipeline` again after `LOST_END_PATIENCE`, and calls `report_end` if it has
/// lost the end of its stream.
fn watch_for_lost_end(
    pipeline: &gstreamer::Element,
    input_ended: Arc<AtomicBool>,
    position: gstreamer::ClockTime,
    report_end: impl FnOnce() + Send + 'static,
) {
    let Some(duration) = pipeline.query_duration::<gstreamer::ClockTime>() else {
        return;
    };
    if !input_ended.load(Ordering::SeqCst) || !is_near_the_end(position, duration) {
        return;
    }
    // A player that is dropped meanwhile must not be kept.
    let pipeline = pipeline.downgrade();
    let spawned = thread::Builder::new()
        .name("PlayerLostEnd".to_owned())
        .spawn(move || {
            thread::sleep(LOST_END_PATIENCE);
            let Some(pipeline) = pipeline.upgrade() else {
                return;
            };
            let (_, state, pending) = pipeline.state(gstreamer::ClockTime::ZERO);
            if end_is_lost(
                input_ended.load(Ordering::SeqCst),
                state == gstreamer::State::Playing && pending == gstreamer::State::VoidPending,
                position,
                pipeline.query_position::<gstreamer::ClockTime>(),
                duration,
            ) {
                log::warn!("GStreamer lost the end of a media stream");
                report_end();
            }
        });
    if spawned.is_err() {
        log::warn!("No thread to watch for the end of a media stream");
    }
}

fn metadata_from_media_info(media_info: &gstreamer_play::PlayMediaInfo) -> Result<Metadata, ()> {
    let dur = media_info.duration();
    let duration = if let Some(dur) = dur {
        let mut nanos = dur.nseconds();
        nanos %= 1_000_000_000;
        let seconds = dur.seconds();
        Some(time::Duration::new(seconds, nanos as u32))
    } else {
        None
    };

    let mut audio_tracks = Vec::new();
    let mut video_tracks = Vec::new();

    let format = media_info
        .container_format()
        .unwrap_or_else(|| glib::GString::from(""))
        .to_string();

    for stream_info in media_info.stream_list() {
        let stream_type = stream_info.stream_type();
        match stream_type.as_str() {
            "audio" => {
                let codec = stream_info
                    .codec()
                    .unwrap_or_else(|| glib::GString::from(""))
                    .to_string();
                audio_tracks.push(codec);
            },
            "video" => {
                let codec = stream_info
                    .codec()
                    .unwrap_or_else(|| glib::GString::from(""))
                    .to_string();
                video_tracks.push(codec);
            },
            _ => {},
        }
    }

    let mut width: u32 = 0;
    let height: u32 = if media_info.number_of_video_streams() > 0 {
        let first_video_stream = &media_info.video_streams()[0];
        width = first_video_stream.width() as u32;
        first_video_stream.height() as u32
    } else {
        0
    };

    let is_seekable = media_info.is_seekable();
    let is_live = media_info.is_live();
    let title = media_info.title().map(|s| s.as_str().to_string());

    Ok(Metadata {
        duration,
        width,
        height,
        format,
        is_seekable,
        audio_tracks,
        video_tracks,
        is_live,
        title,
    })
}

pub struct GStreamerAudioChunk(gstreamer::buffer::MappedBuffer<gstreamer::buffer::Readable>);
impl AsRef<[f32]> for GStreamerAudioChunk {
    fn as_ref(&self) -> &[f32] {
        self.0.as_ref().as_slice_of::<f32>().unwrap_or_default()
    }
}

#[derive(PartialEq)]
enum PlayerSource {
    Seekable(ServoSrc),
    Stream(ServoMediaStreamSrc),
}

impl MallocSizeOf for PlayerSource {
    fn size_of(&self, _ops: &mut malloc_size_of::MallocSizeOfOps) -> usize {
        // Currently both are external types
        0
    }
}

#[derive(MallocSizeOf)]
struct PlayerInner {
    #[ignore_malloc_size_of = "External Type"]
    player: gstreamer_play::Play,
    #[ignore_malloc_size_of = "External Type"]
    signal_adapter: gstreamer_play::PlaySignalAdapter,
    source: Option<PlayerSource>,
    #[ignore_malloc_size_of = "External Type"]
    video_sink: gstreamer_app::AppSink,
    input_size: u64,
    seekable: bool,
    #[ignore_malloc_size_of = "External Type"]
    play_state: gstreamer_play::PlayState,
    paused: Cell<bool>,
    can_resume: Cell<bool>,
    playback_rate: Cell<f64>,
    muted: Cell<bool>,
    volume: Cell<f64>,
    stream_type: StreamType,
    last_metadata: Option<Metadata>,
    #[ignore_malloc_size_of = "External Type"]
    cat: gstreamer::DebugCategory,
    #[conditional_malloc_size_of]
    enough_data: Arc<AtomicBool>,
    /// To allow teardown to free seek_data that is waiting for the script thread.
    seek_lock: Option<SeekLock>,
    /// Set when the player is being dropped. No `seek_data` waits from then on.
    #[conditional_malloc_size_of]
    closing: Arc<AtomicBool>,
    /// Set while the pipeline has been given the end of its stream. See `end_is_lost`.
    #[conditional_malloc_size_of]
    input_ended: Arc<AtomicBool>,
    audio_track: TrackChoice,
    video_track: TrackChoice,
}

impl PlayerInner {
    pub fn set_input_size(&mut self, size: u64) -> Result<(), PlayerError> {
        // Set input_size to proxy its value, since it
        // could be set by the user before calling .setup().
        self.input_size = size;
        if let Some(PlayerSource::Seekable(ref mut source)) = self.source {
            source.set_size(if size > 0 {
                size as i64
            } else {
                -1 // live source
            });
        }
        Ok(())
    }

    pub fn set_seekable(&mut self, seekable: bool) -> Result<(), PlayerError> {
        self.seekable = seekable;
        if let Some(PlayerSource::Seekable(ref mut source)) = self.source {
            source.set_seekable(seekable);
        }
        Ok(())
    }

    pub fn set_mute(&mut self, muted: bool) -> Result<(), PlayerError> {
        if self.muted.get() == muted {
            return Ok(());
        }

        self.muted.set(muted);
        self.player.set_mute(muted);
        Ok(())
    }

    pub fn muted(&self) -> bool {
        self.muted.get()
    }

    pub fn set_playback_rate(&mut self, playback_rate: f64) -> Result<(), PlayerError> {
        if self.stream_type != StreamType::Seekable {
            return Err(PlayerError::NonSeekableStream);
        }

        if self.playback_rate.get() == playback_rate {
            return Ok(());
        }

        self.playback_rate.set(playback_rate);

        // A change of the rate is a seek. See `lacks_index`.
        if self.lacks_index() {
            return Ok(());
        }

        // The new playback rate will not be passed to the pipeline if the
        // current GstPlay state is less than GST_STATE_PAUSED, which will be
        // set immediately before the initial gstreamer_play_MESSAGE_MEDIA_INFO_UPDATED
        // message is posted to bus.
        if self.last_metadata.is_some() {
            self.player.set_rate(playback_rate);
        }
        Ok(())
    }

    pub fn playback_rate(&self) -> f64 {
        self.playback_rate.get()
    }

    pub fn play(&mut self) -> Result<(), PlayerError> {
        if !self.paused.get() {
            return Ok(());
        }

        self.paused.set(false);
        self.can_resume.set(false);
        self.player.play();
        Ok(())
    }

    pub fn stop(&mut self) -> Result<(), PlayerError> {
        self.input_ended.store(false, Ordering::SeqCst);
        self.player.stop();
        self.audio_track.player_stopped();
        self.video_track.player_stopped();
        self.paused.set(true);
        self.can_resume.set(false);
        self.last_metadata = None;
        self.source = None;
        Ok(())
    }

    pub fn pause(&mut self) -> Result<(), PlayerError> {
        if self.paused.get() {
            return Ok(());
        }

        self.paused.set(true);
        self.can_resume.set(true);
        self.player.pause();
        Ok(())
    }

    pub fn paused(&self) -> bool {
        self.paused.get()
    }

    pub fn can_resume(&self) -> bool {
        self.can_resume.get()
    }

    pub fn end_of_stream(&mut self) -> Result<(), PlayerError> {
        match self.source {
            Some(ref mut source) => {
                if let PlayerSource::Seekable(source) = source {
                    source
                        .push_end_of_stream()
                        .map(|_| self.input_ended.store(true, Ordering::SeqCst))
                        .map_err(|_| PlayerError::EOSFailed)
                } else {
                    Ok(())
                }
            },
            _ => Ok(()),
        }
    }

    /// Whether the resource is one that `matroskademux` cannot seek in. A seek that fails is a
    /// fatal error to GstPlay, so the player must not be told to seek.
    fn lacks_index(&self) -> bool {
        matches!(&self.source, Some(PlayerSource::Seekable(source)) if source.lacks_index())
    }

    pub fn seek(&mut self, time: f64) -> Result<(), PlayerError> {
        if self.stream_type != StreamType::Seekable || self.lacks_index() {
            return Err(PlayerError::NonSeekableStream);
        }
        if let Some(ref metadata) = self.last_metadata &&
            let Some(ref duration) = metadata.duration &&
            duration < &time::Duration::new(time as u64, 0)
        {
            gstreamer::warning!(self.cat, obj = &self.player, "Trying to seek out of range");
            return Err(PlayerError::SeekOutOfRange);
        }

        let Some(target) = seek_target(time) else {
            gstreamer::warning!(self.cat, obj = &self.player, "Trying to seek out of range");
            return Err(PlayerError::SeekOutOfRange);
        };
        self.player.seek(target);
        Ok(())
    }

    pub fn set_volume(&mut self, volume: f64) -> Result<(), PlayerError> {
        if self.volume.get() == volume {
            return Ok(());
        }

        self.volume.set(volume);
        self.player.set_volume(volume);
        Ok(())
    }

    pub fn volume(&self) -> f64 {
        self.volume.get()
    }

    pub fn push_data(&mut self, data: Vec<u8>) -> Result<(), PlayerError> {
        if let Some(PlayerSource::Seekable(ref mut source)) = self.source {
            if self.enough_data.load(Ordering::Relaxed) {
                return Err(PlayerError::EnoughData);
            }
            self.input_ended.store(false, Ordering::SeqCst);
            return source
                .push_buffer(data)
                .map(|_| ())
                .map_err(|_| PlayerError::BufferPushFailed);
        }
        Err(PlayerError::BufferPushFailed)
    }

    /// Only `push_data` makes this false, in the caller's thread, so the answer holds for the
    /// caller's next push.
    pub fn has_room(&self) -> bool {
        !self.enough_data.load(Ordering::Relaxed)
    }

    pub fn set_src(&mut self, source: PlayerSource) {
        self.source = Some(source);
    }

    pub fn buffered(&self) -> Vec<Range<f64>> {
        let mut buffered_ranges = vec![];

        let Some(duration) = self
            .last_metadata
            .as_ref()
            .and_then(|metadata| metadata.duration)
        else {
            return buffered_ranges;
        };

        let pipeline = self.player.pipeline();
        let mut buffering = gstreamer::query::Buffering::new(gstreamer::Format::Percent);
        if pipeline.query(&mut buffering) {
            let ranges = buffering.ranges();
            for (start, end) in ranges {
                let start = (if let gstreamer::GenericFormattedValue::Percent(start) = start {
                    start.unwrap()
                } else {
                    gstreamer::format::Percent::from_percent(0)
                } / gstreamer::format::Percent::MAX) as f64 *
                    duration.as_secs_f64();
                let end = (if let gstreamer::GenericFormattedValue::Percent(end) = end {
                    end.unwrap()
                } else {
                    gstreamer::format::Percent::from_percent(0)
                } / gstreamer::format::Percent::MAX) as f64 *
                    duration.as_secs_f64();
                buffered_ranges.push(Range { start, end });
            }
        }

        buffered_ranges
    }

    pub fn seekable(&self) -> Vec<Range<f64>> {
        // Not even what is buffered can be sought.
        if self.lacks_index() {
            return vec![];
        }

        // if the servosrc is seekable, we should return the duration of the media
        if let Some(metadata) = self.last_metadata.as_ref() &&
            metadata.is_seekable
        {
            return vec![seekable_range(metadata.duration)];
        }

        // if the servosrc is not seekable, we should return the buffered range
        self.buffered()
    }

    fn set_stream(&mut self, stream: &MediaStreamId, only_stream: bool) -> Result<(), PlayerError> {
        debug_assert!(self.stream_type == StreamType::Stream);
        let Some(PlayerSource::Stream(ref source)) = self.source else {
            return Err(PlayerError::SetStreamFailed);
        };

        let stream = get_stream(stream).expect("Media streams registry does not contain such ID");
        let mut stream = stream.lock().unwrap();
        let Some(stream) = stream.as_mut_any().downcast_mut::<GStreamerMediaStream>() else {
            return Err(PlayerError::SetStreamFailed);
        };

        let playbin = self
            .player
            .pipeline()
            .dynamic_cast::<gstreamer::Pipeline>()
            .unwrap();
        let clock = gstreamer::SystemClock::obtain();
        playbin.set_base_time(*BACKEND_BASE_TIME);
        playbin.set_start_time(gstreamer::ClockTime::NONE);
        playbin.use_clock(Some(&clock));
        source
            .set_stream(stream, only_stream)
            .map_err(|_| PlayerError::SetStreamFailed)
    }

    fn set_audio_track(&mut self, stream_index: i32, enabled: bool) -> Result<(), PlayerError> {
        let wanted = TrackChoice {
            index: stream_index,
            enabled,
        };
        self.audio_track.change(wanted, || {
            self.player
                .set_audio_track(stream_index)
                .map_err(|_| PlayerError::SetTrackFailed)?;
            self.player.set_audio_track_enabled(enabled);
            Ok(())
        })
    }

    fn set_video_track(&mut self, stream_index: i32, enabled: bool) -> Result<(), PlayerError> {
        let wanted = TrackChoice {
            index: stream_index,
            enabled,
        };
        self.video_track.change(wanted, || {
            self.player
                .set_video_track(stream_index)
                .map_err(|_| PlayerError::SetTrackFailed)?;
            self.player.set_video_track_enabled(enabled);
            Ok(())
        })
    }
}

macro_rules! notify(
    ($observer:expr_2021, $event:expr_2021) => {
        $observer.lock().unwrap().send($event)
    };
);

struct SeekChannel {
    sender: SeekLock,
    recv: GenericReceiver<SeekLockMsg>,
    closing: Arc<AtomicBool>,
}

impl SeekChannel {
    fn new(closing: Arc<AtomicBool>) -> Self {
        let (sender, recv) =
            generic_channel::channel::<SeekLockMsg>().expect("Couldn't create IPC channel");
        Self {
            sender: SeekLock {
                lock_channel: sender,
            },
            recv,
            closing,
        }
    }

    fn sender(&self) -> SeekLock {
        self.sender.clone()
    }

    /// Waits for the answer of the script thread. There is none once the player
    /// is being dropped: the script thread does that, and waits for GStreamer.
    fn _await(&self) -> Option<SeekLockMsg> {
        while !self.closing.load(Ordering::SeqCst) {
            match self.recv.try_recv_timeout(SEEK_POLL) {
                Ok(message) => return (!self.closing.load(Ordering::SeqCst)).then_some(message),
                Err(TryReceiveError::Empty) => {},
                Err(TryReceiveError::ReceiveError(_)) => break,
            }
        }
        None
    }
}

#[derive(MallocSizeOf)]
pub struct GStreamerPlayer {
    /// The player unique ID.
    id: usize,
    /// The ID of the client context this player belongs to.
    context_id: ClientContextId,
    /// Channel to communicate with the owner GStreamerBackend instance.
    #[conditional_malloc_size_of]
    backend_chan: Arc<Mutex<Sender<BackendMsg>>>,
    #[conditional_malloc_size_of]
    inner: RefCell<Option<Arc<Mutex<PlayerInner>>>>,
    #[conditional_malloc_size_of]
    observer: Arc<Mutex<GenericCallback<PlayerEvent>>>,
    #[ignore_malloc_size_of = "External Type"]
    audio_renderer: Option<Arc<Mutex<dyn AudioRenderer>>>,
    #[ignore_malloc_size_of = "External Type"]
    video_renderer: Option<Arc<Mutex<dyn VideoFrameRenderer>>>,
    /// Indicates whether the setup was succesfully performed and
    /// we are ready to consume a/v data.
    #[conditional_malloc_size_of]
    is_ready: Arc<Once>,
    /// Indicates whether the type of media stream to be played is a live stream.
    stream_type: StreamType,
    /// Decorator used to setup the video sink and process the produced frames.
    #[conditional_malloc_size_of]
    render: Arc<Mutex<GStreamerRender>>,
    /// Whether to enable download buffering. This is only enabled heuristically for some media,
    /// because it causes issues in certain situations. See <https://github.com/servo/servo/issues/23241>.
    download_buffering_enabled: AtomicBool,
}

/// downloadbuffer keeps the download in the user cache directory and it will
/// make the whole pipeline fail if it can't be accessed.
fn ensure_download_directory() -> bool {
    let cache_dir = glib::user_cache_dir();
    match std::fs::create_dir_all(&cache_dir) {
        Ok(()) => true,
        Err(error) => {
            gstreamer::warning!(
                gstreamer::DebugCategory::get("servoplayer").unwrap(),
                "Can't use cache dir {:?} ({}), won't be able to use progressive download",
                cache_dir,
                error
            );
            false
        },
    }
}

impl GStreamerPlayer {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: usize,
        context_id: &ClientContextId,
        backend_chan: Arc<Mutex<Sender<BackendMsg>>>,
        stream_type: StreamType,
        observer: GenericCallback<PlayerEvent>,
        video_renderer: Option<Arc<Mutex<dyn VideoFrameRenderer>>>,
        audio_renderer: Option<Arc<Mutex<dyn AudioRenderer>>>,
        gl_context: Box<dyn PlayerGLContext>,
    ) -> GStreamerPlayer {
        let _ = gstreamer::DebugCategory::new(
            "servoplayer",
            gstreamer::DebugColorFlags::empty(),
            Some("Servo player"),
        );

        Self {
            id,
            context_id: *context_id,
            backend_chan,
            inner: RefCell::new(None),
            observer: Arc::new(Mutex::new(observer)),
            audio_renderer,
            video_renderer,
            is_ready: Arc::new(Once::new()),
            stream_type,
            render: Arc::new(Mutex::new(GStreamerRender::new(gl_context))),
            download_buffering_enabled: AtomicBool::new(false),
        }
    }

    fn setup(&self) -> Result<(), PlayerError> {
        if self.inner.borrow().is_some() {
            return Ok(());
        }

        // Check that we actually have and can load the elements that we need to
        // make this work.
        for element in ["playbin3", "decodebin3", "queue"] {
            let is_loadable = gstreamer::ElementFactory::find(element)
                .is_some_and(|factory| factory.load().is_ok());
            if !is_loadable {
                return Err(PlayerError::Backend(format!(
                    "Missing dependency: {}",
                    element
                )));
            }
        }

        let player = gstreamer_play::Play::default();
        let signal_adapter = gstreamer_play::PlaySignalAdapter::new_sync_emit(&player);
        let pipeline = player.pipeline();

        // FIXME(#43421): The progressive downloading breaks playback on Android.
        if !cfg!(target_os = "android") &&
            self.download_buffering_enabled.load(Ordering::Relaxed) &&
            !crate::in_media_process() &&
            ensure_download_directory()
        {
            // Set player to perform progressive downloading. This will make the
            // player store the downloaded media in a local temporary file for
            // faster playback of already-downloaded chunks.
            let flags = pipeline.property_value("flags");
            let flags_class = match glib::FlagsClass::with_type(flags.type_()) {
                Some(flags) => flags,
                None => {
                    return Err(PlayerError::Backend(
                        "FlagsClass creation failed".to_owned(),
                    ));
                },
            };
            let flags_class = match flags_class.builder_with_value(flags) {
                Some(class) => class,
                None => {
                    return Err(PlayerError::Backend(
                        "FlagsClass creation failed".to_owned(),
                    ));
                },
            };
            let Some(flags) = flags_class.set_by_nick("download").build() else {
                return Err(PlayerError::Backend(
                    "FlagsClass creation failed".to_owned(),
                ));
            };
            pipeline.set_property_from_value("flags", &flags);
        }

        // Set max size for the player buffer.
        pipeline.set_property("buffer-size", MAX_BUFFER_SIZE);

        // Set player position interval update to 0.5 seconds.
        let mut config = player.config();
        config.set_position_update_interval(500u32);
        player
            .set_config(config)
            .map_err(|e| PlayerError::Backend(e.to_string()))?;

        if self.audio_renderer.is_none() && crate::in_media_process() {
            // The sound goes through a pipe to the first process, which has the device
            // (issue #460).
            let audio_sink = crate::media_process_sink()
                .ok_or_else(|| PlayerError::Backend("there is no pipe for the sound".to_owned()))?;
            pipeline.set_property("audio-sink", &audio_sink);
        }

        if let Some(ref audio_renderer) = self.audio_renderer {
            // The renderer reads 32-bit floats. Without caps the pipeline hands over what the
            // decoder makes, which with `playbin` need not be that, and the page hears silence.
            let caps = gstreamer::Caps::builder("audio/x-raw")
                .field("format", gstreamer_audio::AUDIO_FORMAT_F32.to_str())
                .field("layout", "interleaved")
                .build();
            let audio_sink = gstreamer::ElementFactory::make("appsink")
                .property("caps", &caps)
                .build()
                .map_err(|error| {
                    PlayerError::Backend(format!("appsink creation failed: {error:?}"))
                })?;

            pipeline.set_property("audio-sink", &audio_sink);

            let audio_sink = audio_sink.dynamic_cast::<gstreamer_app::AppSink>().unwrap();

            let weak_audio_renderer = Arc::downgrade(audio_renderer);

            audio_sink.set_callbacks(
                gstreamer_app::AppSinkCallbacks::builder()
                    .new_preroll(|_| Ok(gstreamer::FlowSuccess::Ok))
                    .new_sample(move |audio_sink| {
                        let sample = audio_sink
                            .pull_sample()
                            .map_err(|_| gstreamer::FlowError::Eos)?;
                        let buffer = sample.buffer_owned().ok_or(gstreamer::FlowError::Error)?;
                        let audio_info = sample
                            .caps()
                            .and_then(|caps| gstreamer_audio::AudioInfo::from_caps(caps).ok())
                            .ok_or(gstreamer::FlowError::Error)?;
                        let positions =
                            audio_info.positions().ok_or(gstreamer::FlowError::Error)?;

                        let Some(audio_renderer) = weak_audio_renderer.upgrade() else {
                            return Err(gstreamer::FlowError::Flushing);
                        };

                        for position in positions.iter() {
                            let buffer = buffer.clone();
                            let map = match buffer.into_mapped_buffer_readable() {
                                Ok(map) => map,
                                _ => {
                                    return Err(gstreamer::FlowError::Error);
                                },
                            };
                            let chunk = Box::new(GStreamerAudioChunk(map));
                            let channel = position.to_mask() as u32;

                            audio_renderer.lock().unwrap().render(chunk, channel);
                        }
                        Ok(gstreamer::FlowSuccess::Ok)
                    })
                    .build(),
            );
        }

        let video_sink = self.render.lock().unwrap().setup_video_sink(&pipeline)?;

        // There's a known bug in gstreamer that may cause a wrong transition
        // to the ready state while setting the uri property:
        // https://cgit.freedesktop.org/gstreamer/gst-plugins-bad/commit/?id=afbbc3a97ec391c6a582f3c746965fdc3eb3e1f3
        // This may affect things like setting the config, so until the bug is
        // fixed, make sure that state dependent code happens before this line.
        // The estimated version for the fix is 1.14.5 / 1.15.1.
        // https://github.com/servo/servo/issues/22010#issuecomment-432599657
        let uri = match self.stream_type {
            StreamType::Stream => {
                register_servo_media_stream_src().map_err(|error| {
                    PlayerError::Backend(format!(
                        "servomediastreamsrc registration error: {error:?}"
                    ))
                })?;
                "mediastream://".to_value()
            },
            StreamType::Seekable => {
                register_servo_src().map_err(|error| {
                    PlayerError::Backend(format!("servosrc registration error: {error:?}"))
                })?;
                "servosrc://".to_value()
            },
            // `GStreamerBackend::plays_frames` is false.
            StreamType::Frames => return Err(PlayerError::SetStreamFailed),
        };
        player.set_property("uri", &uri);

        // No video_renderers no video
        if self.video_renderer.is_none() {
            player.set_video_track_enabled(false);
        }

        *self.inner.borrow_mut() = Some(Arc::new(Mutex::new(PlayerInner {
            player,
            signal_adapter: signal_adapter.clone(),
            source: None,
            video_sink,
            input_size: 0,
            seekable: true,
            play_state: gstreamer_play::PlayState::Stopped,
            paused: Cell::new(DEFAULT_PAUSED),
            can_resume: Cell::new(DEFAULT_CAN_RESUME),
            playback_rate: Cell::new(DEFAULT_PLAYBACK_RATE),
            muted: Cell::new(DEFAULT_MUTED),
            volume: Cell::new(DEFAULT_VOLUME),
            stream_type: self.stream_type,
            last_metadata: None,
            cat: gstreamer::DebugCategory::get("servoplayer").unwrap(),
            enough_data: Arc::new(AtomicBool::new(false)),
            seek_lock: None,
            closing: Arc::new(AtomicBool::new(false)),
            input_ended: Arc::new(AtomicBool::new(false)),
            audio_track: TrackChoice::first(true),
            // Disabled above if there is nothing to show video with.
            video_track: TrackChoice::first(self.video_renderer.is_some()),
        })));

        let inner = self.inner.borrow();
        let inner = inner.as_ref().unwrap();
        let observer = self.observer.clone();
        let input_ended = inner.lock().unwrap().input_ended.clone();
        // Handle `end-of-stream` signal.
        signal_adapter.connect_end_of_stream(move |_| {
            // The end was not lost. The pipeline stays playing with its position at the end,
            // which `watch_for_lost_end` would otherwise report a second time.
            input_ended.store(false, Ordering::SeqCst);
            let _ = notify!(observer, PlayerEvent::EndOfStream);
        });

        let observer = self.observer.clone();
        // Handle `error` signal
        signal_adapter.connect_error(move |_self, error, _details| {
            let _ = notify!(observer, PlayerEvent::Error(error.to_string()));
        });

        let weak_inner = Arc::downgrade(inner);
        let observer = self.observer.clone();
        // Handle `state-changed` signal.
        signal_adapter.connect_state_changed(move |_, play_state| {
            let Some(inner_clone) = weak_inner.upgrade() else {
                return;
            };
            inner_clone.lock().unwrap().play_state = play_state;

            let state = match play_state {
                gstreamer_play::PlayState::Buffering => Some(PlaybackState::Buffering),
                gstreamer_play::PlayState::Stopped => Some(PlaybackState::Stopped),
                gstreamer_play::PlayState::Paused => Some(PlaybackState::Paused),
                gstreamer_play::PlayState::Playing => Some(PlaybackState::Playing),
                _ => None,
            };
            if let Some(v) = state {
                let _ = notify!(observer, PlayerEvent::StateChanged(v));
            }
        });

        let observer = self.observer.clone();
        let pipeline = inner.lock().unwrap().player.pipeline().downgrade();
        let input_ended = inner.lock().unwrap().input_ended.clone();
        // Handle `position-update` signal. It only comes when the position has changed.
        signal_adapter.connect_position_updated(move |_, position| {
            let Some(position) = position else {
                return;
            };
            let _ = notify!(
                observer,
                PlayerEvent::PositionChanged(position.seconds_f64())
            );
            let observer = observer.clone();
            if let Some(pipeline) = pipeline.upgrade() {
                watch_for_lost_end(&pipeline, input_ended.clone(), position, move || {
                    let _ = notify!(observer, PlayerEvent::EndOfStream);
                });
            }
        });

        let observer = self.observer.clone();
        // Handle `seek-done` signal.
        signal_adapter.connect_seek_done(move |_, position| {
            let _ = notify!(observer, PlayerEvent::SeekDone(position.seconds_f64()));
        });

        // Handle `media-info-updated` signal.
        let weak_inner = Arc::downgrade(inner);
        let observer = self.observer.clone();
        signal_adapter.connect_media_info_updated(move |_, info| {
            let Ok(mut metadata) = metadata_from_media_info(info) else {
                return;
            };

            let Some(inner_clone) = weak_inner.upgrade() else {
                return;
            };
            let mut inner = inner_clone.lock().unwrap();

            // GstPlay posts the first media information before it has asked the pipeline for
            // the duration. A media element that reaches HAVE_METADATA without a duration has
            // nothing seekable, and drops a seek that a page makes on `loadedmetadata`.
            if metadata.duration.is_none() {
                metadata.duration = inner
                    .player
                    .pipeline()
                    .query_duration::<gstreamer::ClockTime>()
                    .map(time::Duration::from);
            }

            // The demuxer says that it can seek also where it cannot.
            metadata.is_seekable &= !inner.lacks_index();

            if inner.last_metadata.as_ref() == Some(&metadata) {
                return;
            }

            // TODO: Workaround to generate expected `paused` state change event.
            // <https://github.com/servo/servo/issues/40740>
            let mut send_pause_event = false;

            if inner.last_metadata.is_none() {
                if metadata.is_seekable && inner.playback_rate.get() != DEFAULT_PLAYBACK_RATE {
                    // The `paused` state change event will be fired after the
                    // seek initiated by the playback rate change has
                    // completed.
                    inner.player.set_rate(inner.playback_rate.get());
                } else if inner.play_state == gstreamer_play::PlayState::Paused {
                    // We need to send the paused event for non seekable push streams.
                    send_pause_event = true;
                }
            }

            let new_duration = metadata.duration;
            let duration_changed = new_duration.is_some() &&
                inner
                    .last_metadata
                    .as_ref()
                    .is_some_and(|last_metadata| last_metadata.duration != new_duration);

            inner.last_metadata = Some(metadata.clone());
            gstreamer::info!(
                inner.cat,
                obj = &inner.player,
                "Metadata updated: {:?}",
                metadata
            );
            let _ = notify!(observer, PlayerEvent::MetadataUpdated(metadata));

            // We need to check this here because there is no guarantee that
            // duration-changed and media-info-updated come in the same order.
            // If the latter arrives before the former, it will look like the
            // new duration was the old one.
            if duration_changed {
                gstreamer::info!(
                    inner.cat,
                    obj = &inner.player,
                    "Duration changed with metadata: {:?}",
                    new_duration
                );
                let _ = notify!(observer, PlayerEvent::DurationChanged(new_duration));
            }

            if send_pause_event {
                let _ = notify!(observer, PlayerEvent::StateChanged(PlaybackState::Paused));
            }
        });

        // Handle `duration-changed` signal.
        let weak_inner = Arc::downgrade(inner);
        let observer = self.observer.clone();
        signal_adapter.connect_duration_changed(move |_, duration| {
            let duration = duration.map(|duration| {
                time::Duration::new(
                    duration.seconds(),
                    (duration.nseconds() % 1_000_000_000) as u32,
                )
            });

            let Some(inner_clone) = weak_inner.upgrade() else {
                return;
            };
            let mut inner = inner_clone.lock().unwrap();
            if let Some(ref mut metadata) = inner.last_metadata &&
                metadata.duration != duration
            {
                metadata.duration = duration;
                gstreamer::info!(
                    inner.cat,
                    obj = &inner.player,
                    "Duration changed: {:?}",
                    duration
                );
                let _ = notify!(observer, PlayerEvent::DurationChanged(duration));
            }
        });

        if let Some(video_renderer) = self.video_renderer.clone() {
            // Creates a closure that renders a frame using the video_renderer
            // Used in the preroll and sample callbacks
            let render_sample = {
                let render = self.render.clone();
                let observer = self.observer.clone();
                let weak_video_renderer = Arc::downgrade(&video_renderer);

                move |sample: gstreamer::Sample| {
                    let Some(frame) = render.lock().unwrap().get_frame_from_sample(sample) else {
                        return Err(gstreamer::FlowError::Error);
                    };

                    match weak_video_renderer.upgrade() {
                        Some(video_renderer) => {
                            video_renderer.lock().unwrap().render(frame);
                        },
                        _ => {
                            return Err(gstreamer::FlowError::Flushing);
                        },
                    };

                    let _ = notify!(observer, PlayerEvent::VideoFrameUpdated);
                    Ok(gstreamer::FlowSuccess::Ok)
                }
            };

            // Set video_sink callbacks.
            inner.lock().unwrap().video_sink.set_callbacks(
                gstreamer_app::AppSinkCallbacks::builder()
                    .new_preroll({
                        let render_sample = render_sample.clone();
                        move |video_sink| {
                            render_sample(
                                video_sink
                                    .pull_preroll()
                                    .map_err(|_| gstreamer::FlowError::Eos)?,
                            )
                        }
                    })
                    .new_sample(move |video_sink| {
                        render_sample(
                            video_sink
                                .pull_sample()
                                .map_err(|_| gstreamer::FlowError::Eos)?,
                        )
                    })
                    .build(),
            );
        };

        let (receiver, error_handler_id) = {
            let weak_inner = Arc::downgrade(inner);
            let inner = inner.lock().unwrap();
            let pipeline = inner.player.pipeline();

            let (sender, receiver) = mpsc::channel();

            let sender = Arc::new(Mutex::new(sender));
            let sender_clone = sender.clone();
            let is_ready_clone = self.is_ready.clone();
            let observer = self.observer.clone();
            pipeline.connect("source-setup", false, move |args| {
                let source = args[1].get::<gstreamer::Element>().unwrap();

                let inner_clone = weak_inner.upgrade()?;
                let mut inner = inner_clone.lock().unwrap();
                let source = match inner.stream_type {
                    StreamType::Seekable => {
                        let servosrc = source
                            .dynamic_cast::<ServoSrc>()
                            .expect("Source element is expected to be a ServoSrc!");

                        if inner.input_size > 0 {
                            servosrc.set_size(inner.input_size as i64);
                        }
                        servosrc.set_seekable(inner.seekable);

                        let sender_clone = sender.clone();
                        let is_ready = is_ready_clone.clone();
                        let observer_ = observer.clone();
                        let observer__ = observer.clone();
                        let observer___ = observer.clone();
                        let weak_servosrc = servosrc.downgrade();
                        let enough_data_ = inner.enough_data.clone();
                        let enough_data__ = inner.enough_data.clone();
                        let closing = inner.closing.clone();
                        let input_ended = inner.input_ended.clone();
                        let seek_channel = Arc::new(Mutex::new(SeekChannel::new(closing.clone())));
                        inner.seek_lock = Some(seek_channel.lock().unwrap().sender());
                        servosrc.set_callbacks(
                            gstreamer_app::AppSrcCallbacks::builder()
                                .need_data(move |_, _| {
                                    // We block the caller of the setup method until we get
                                    // the first need-data signal, so we ensure that we
                                    // don't miss any data between the moment the client
                                    // calls setup and the player is actually ready to
                                    // get any data.
                                    is_ready.call_once(|| {
                                        let _ = sender_clone.lock().unwrap().send(Ok(()));
                                    });

                                    enough_data_.store(false, Ordering::Relaxed);
                                    let _ = notify!(observer_, PlayerEvent::NeedData);
                                })
                                .enough_data(move |_| {
                                    enough_data__.store(true, Ordering::Relaxed);
                                    let _ = notify!(observer__, PlayerEvent::EnoughData);
                                })
                                .seek_data(move |_, offset| {
                                    if closing.load(Ordering::SeqCst) {
                                        return false;
                                    }
                                    let Some(servosrc_) = weak_servosrc.upgrade() else {
                                        return false;
                                    };
                                    let (ret, ack_channel) = if servosrc_.set_seek_offset(offset) {
                                        input_ended.store(false, Ordering::SeqCst);
                                        let _ = notify!(
                                            observer___,
                                            PlayerEvent::SeekData(
                                                offset,
                                                seek_channel.lock().unwrap().sender()
                                            )
                                        );
                                        let Some((ret, ack_channel)) =
                                            seek_channel.lock().unwrap()._await()
                                        else {
                                            return false;
                                        };
                                        (ret, Some(ack_channel))
                                    } else {
                                        (true, None)
                                    };

                                    servosrc_.set_seek_done();
                                    if let Some(ack_channel) = ack_channel {
                                        ack_channel.send(()).unwrap();
                                    }
                                    ret
                                })
                                .build(),
                        );

                        PlayerSource::Seekable(servosrc)
                    },
                    // The pipeline is not made for frames: see the `uri` above.
                    StreamType::Frames => return None,
                    StreamType::Stream => {
                        let media_stream_src = source
                            .dynamic_cast::<ServoMediaStreamSrc>()
                            .expect("Source element is expected to be a ServoMediaStreamSrc!");
                        let sender_clone = sender.clone();
                        is_ready_clone.call_once(|| {
                            let _ = notify!(sender_clone, Ok(()));
                        });
                        PlayerSource::Stream(media_stream_src)
                    },
                };

                inner.set_src(source);

                None
            });

            let error_handler_id =
                signal_adapter.connect_error(move |signal_adapter, error, _details| {
                    let _ = notify!(sender_clone, Err(PlayerError::Backend(error.to_string())));
                    signal_adapter.play().stop();
                });

            inner.player.pause();

            (receiver, error_handler_id)
        };

        let result = receiver.recv().unwrap();
        glib::signal::signal_handler_disconnect(
            &inner.lock().unwrap().signal_adapter,
            error_handler_id,
        );
        result
    }
}

macro_rules! inner_player_proxy_getter {
    ($fn_name:ident, $return_type:ty, $default_value:expr_2021) => {
        fn $fn_name(&self) -> $return_type {
            if self.setup().is_err() {
                return $default_value;
            }

            let inner = self.inner.borrow();
            let inner = inner.as_ref().unwrap().lock().unwrap();
            inner.$fn_name()
        }
    };
}

macro_rules! inner_player_proxy {
    ($fn_name:ident, $return_type:ty) => {
        fn $fn_name(&self) -> Result<$return_type, PlayerError> {
            self.setup()?;
            let inner = self.inner.borrow();
            let mut inner = inner.as_ref().unwrap().lock().unwrap();
            inner.$fn_name()
        }
    };

    ($fn_name:ident, $arg1:ident, $arg1_type:ty) => {
        fn $fn_name(&self, $arg1: $arg1_type) -> Result<(), PlayerError> {
            self.setup()?;
            let inner = self.inner.borrow();
            let mut inner = inner.as_ref().unwrap().lock().unwrap();
            inner.$fn_name($arg1)
        }
    };

    ($fn_name:ident, $arg1:ident, $arg1_type:ty, $arg2:ident, $arg2_type:ty) => {
        fn $fn_name(&self, $arg1: $arg1_type, $arg2: $arg2_type) -> Result<(), PlayerError> {
            self.setup()?;
            let inner = self.inner.borrow();
            let mut inner = inner.as_ref().unwrap().lock().unwrap();
            inner.$fn_name($arg1, $arg2)
        }
    };
}

impl Player for GStreamerPlayer {
    inner_player_proxy!(play, ());
    inner_player_proxy!(pause, ());
    inner_player_proxy_getter!(paused, bool, DEFAULT_PAUSED);
    inner_player_proxy_getter!(can_resume, bool, DEFAULT_CAN_RESUME);
    inner_player_proxy!(stop, ());
    inner_player_proxy!(end_of_stream, ());
    inner_player_proxy!(set_input_size, size, u64);
    inner_player_proxy!(set_seekable, seekable, bool);
    inner_player_proxy!(set_mute, muted, bool);
    inner_player_proxy_getter!(muted, bool, DEFAULT_MUTED);
    inner_player_proxy!(set_playback_rate, playback_rate, f64);
    inner_player_proxy_getter!(playback_rate, f64, DEFAULT_PLAYBACK_RATE);
    inner_player_proxy!(push_data, data, Vec<u8>);

    fn has_room(&self) -> bool {
        // A player that cannot be set up takes the bytes: `push_data` says what is wrong.
        self.setup().is_err() ||
            self.inner
                .borrow()
                .as_ref()
                .is_none_or(|inner| inner.lock().unwrap().has_room())
    }
    inner_player_proxy!(seek, time, f64);
    inner_player_proxy!(set_volume, volume, f64);
    inner_player_proxy_getter!(volume, f64, DEFAULT_VOLUME);
    inner_player_proxy_getter!(buffered, Vec<Range<f64>>, DEFAULT_TIME_RANGES);
    inner_player_proxy_getter!(seekable, Vec<Range<f64>>, DEFAULT_TIME_RANGES);
    inner_player_proxy!(set_stream, stream, &MediaStreamId, only_stream, bool);
    inner_player_proxy!(set_audio_track, stream_index, i32, enabled, bool);
    inner_player_proxy!(set_video_track, stream_index, i32, enabled, bool);

    fn set_download_buffering_enabled(&self, enable: bool) -> Result<(), PlayerError> {
        // We can't use the default implementation because we need to set the
        // download_buffering_enabled flag before calling setup, which is where
        // the "download" flag is set on the pipeline. That has to happen before
        // the URI is set.
        self.download_buffering_enabled
            .store(enable, Ordering::Relaxed);
        self.setup()?;
        Ok(())
    }

    fn render_use_gl(&self) -> bool {
        self.render.lock().unwrap().is_gl()
    }
}

impl MediaInstance for GStreamerPlayer {
    fn get_id(&self) -> usize {
        self.id
    }

    fn mute(&self, val: bool) -> Result<(), MediaInstanceError> {
        self.set_mute(val).map_err(|_| MediaInstanceError)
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

impl Drop for GStreamerPlayer {
    fn drop(&mut self) {
        let _ = self.stop();
        let (tx_ack, rx_ack) = mpsc::channel();
        let _ = self
            .backend_chan
            .lock()
            .unwrap()
            .send(BackendMsg::Shutdown {
                context: self.context_id,
                id: self.id,
                tx_ack,
            });
        let _ = rx_ack.recv();
        // We dispose the GstPlay from a thread of our own while we still have a
        // reference, so that the GstPlay thread join happens there. Otherwise,
        // if the last reference was held by a GstPlay message being posted, the
        // GstPlay dispose would be done from its own thread and it would be
        // freed while still in use. Besides, the seek_data can be blocked
        // waiting for the script thread, which is this one, busy disposing the
        // player, and GStreamer can ask for more than one seek while it stops.
        // We mark the player as closing and then release the one that waits, so
        // that the join does not wait for us.
        //
        // The join can hang all the same: GStreamer sometimes deadlocks inside
        // itself (seen in gst_pad_stop_task). This thread waits only for a while,
        // and then leaves that one player behind.
        if let Some(inner) = self.inner.borrow_mut().take() {
            inner.lock().unwrap().closing.store(true, Ordering::SeqCst);
            let seek_lock = inner.lock().unwrap().seek_lock.take();
            let player = inner.lock().unwrap().player.clone();
            let (ack_sender, _ack_receiver) =
                generic_channel::channel::<()>().expect("Couldn't create IPC channel");
            if let Some(seek_lock) = seek_lock {
                let _ = seek_lock.lock_channel.send((false, ack_sender));
            }
            let pipeline = player.pipeline();
            let dispose = move || {
                // This code below can be reverted once we ensure we are using the
                // code at
                // https://gitlab.freedesktop.org/gstreamer/gstreamer/-/merge_requests/13022
                // SAFETY: nobody uses the player after this moment. Handlers keep weak refs.
                unsafe {
                    player.run_dispose();
                }
                // Let's ensure the safety we claim above.
                let unique = Arc::try_unwrap(inner).is_ok();
                let play_refs = player.ref_count();
                if !unique || play_refs > 1 {
                    gstreamer::error!(
                        gstreamer::DebugCategory::get("servoplayer").unwrap(),
                        "GStreamerPlayer drop: inner is not unique or player has other references, there be dragons!"
                    );
                    debug_assert!(
                        false,
                        "GStreamerPlayer drop: inner is not unique or player has other references"
                    );
                }
            };
            if !dispose_with_patience(dispose, move || flush_sink_pads(&pipeline)) {
                log::warn!("A media player did not stop in time and is left behind");
            }
        }
    }
}

/// Runs `dispose` on a thread of its own and waits [`DISPOSE_PATIENCE`] for it. `false` when it
/// is not done by then: the thread goes on, and another one calls `release` until it is done, for
/// [`RELEASE_ATTEMPTS`] times.
fn dispose_with_patience(
    dispose: impl FnOnce() + Send + 'static,
    release: impl Fn() + Send + 'static,
) -> bool {
    let (disposed_sender, disposed_receiver) = mpsc::channel();
    thread::Builder::new()
        .name("PlayerDispose".to_owned())
        .spawn(move || {
            dispose();
            let _ = disposed_sender.send(());
        })
        .expect("Couldn't spawn the thread that disposes a player");
    if disposed_receiver.recv_timeout(DISPOSE_PATIENCE) != Err(mpsc::RecvTimeoutError::Timeout) {
        return true;
    }
    thread::Builder::new()
        .name("PlayerRelease".to_owned())
        .spawn(move || {
            for _ in 0..RELEASE_ATTEMPTS {
                release();
                if disposed_receiver.recv_timeout(DISPOSE_PATIENCE) !=
                    Err(mpsc::RecvTimeoutError::Timeout)
                {
                    log::warn!("A media player that was left behind has stopped");
                    return;
                }
            }
        })
        .expect("Couldn't spawn the thread that releases a player");
    false
}

/// Sets every sink pad in `pipeline` to flushing. A streaming thread that waits for data in a
/// queue then ends its turn and lets go of the lock that a change of state waits for.
fn flush_sink_pads(pipeline: &gstreamer::Element) {
    let Some(bin) = pipeline.downcast_ref::<gstreamer::Bin>() else {
        return;
    };
    // An iterator of a bin that changed answers with the same error forever: stop there.
    for element in bin.iterate_recurse().into_iter().map_while(Result::ok) {
        for pad in element.sink_pads() {
            pad.send_event(gstreamer::event::FlushStart::new());
        }
    }
}

/// What can be sought in a seekable resource. A length that is not known yet is Infinity to the
/// page, which may seek all the same: with no range, the element would drop that seek (issue
/// #1488).
fn seekable_range(duration: Option<time::Duration>) -> Range<f64> {
    Range {
        start: 0.0,
        end: duration.map_or(f64::INFINITY, |duration| duration.as_secs_f64()),
    }
}

/// Where GStreamer is told to go for a time in seconds, `None` for one that it cannot be told.
/// While the length is unknown, no end cuts what a page asks for, such as `Number.MAX_VALUE`:
/// `ClockTime` panics at `u64::MAX`, and GStreamer's seek takes a signed number.
fn seek_target(time: f64) -> Option<gstreamer::ClockTime> {
    let nanoseconds = time * 1_000_000_000.;
    (nanoseconds < i64::MAX as f64).then(|| gstreamer::ClockTime::from_nseconds(nanoseconds as u64))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_time_too_large_for_the_clock_is_not_sought() {
        assert_eq!(seek_target(f64::MAX), None);
        assert_eq!(seek_target(1e101), None);
        assert_eq!(
            seek_target(1.5),
            Some(gstreamer::ClockTime::from_mseconds(1500))
        );
    }

    #[test]
    fn a_resource_of_unknown_length_can_be_sought() {
        assert_eq!(seekable_range(None), 0.0..f64::INFINITY);
        assert_eq!(
            seekable_range(Some(time::Duration::from_millis(1500))),
            0.0..1.5
        );
    }

    /// Runs `_await` twice on a thread of its own and returns what it got.
    fn await_twice(channel: SeekChannel) -> mpsc::Receiver<[bool; 2]> {
        let (done_sender, done_receiver) = mpsc::channel();
        thread::spawn(move || {
            let released = [channel._await().is_none(), channel._await().is_none()];
            let _ = done_sender.send(released);
        });
        done_receiver
    }

    #[test]
    fn no_seek_waits_for_a_player_that_is_closing() {
        let closing = Arc::new(AtomicBool::new(false));
        let done = await_twice(SeekChannel::new(closing.clone()));
        // The first wait has begun or is about to; both have to end.
        thread::sleep(SEEK_POLL * 3);
        assert!(done.try_recv().is_err());
        closing.store(true, Ordering::SeqCst);
        assert_eq!(
            done.recv_timeout(time::Duration::from_secs(10)),
            Ok([true, true])
        );
    }

    #[test]
    fn a_playing_stream_that_stands_at_its_end_has_lost_it() {
        let milliseconds = gstreamer::ClockTime::from_mseconds;
        let duration = milliseconds(5008);
        let stuck = milliseconds(5006);
        assert!(end_is_lost(true, true, stuck, Some(stuck), duration));
        // More data may come.
        assert!(!end_is_lost(false, true, stuck, Some(stuck), duration));
        // Paused, or waiting for something.
        assert!(!end_is_lost(true, false, stuck, Some(stuck), duration));
        // Still playing.
        assert!(!end_is_lost(true, true, stuck, Some(duration), duration));
        assert!(!end_is_lost(true, true, stuck, None, duration));
        // Stands still far from the end.
        let early = milliseconds(4000);
        assert!(!end_is_lost(true, true, early, Some(early), duration));
    }

    #[test]
    fn a_seek_of_an_open_player_gets_its_answer() {
        let channel = SeekChannel::new(Arc::new(AtomicBool::new(false)));
        let (ack_sender, _ack_receiver) =
            generic_channel::channel::<()>().expect("Couldn't create IPC channel");
        channel
            .sender()
            .lock_channel
            .send((true, ack_sender))
            .unwrap();
        assert!(matches!(channel._await(), Some((true, _))));
    }

    #[test]
    fn a_disposal_that_hangs_is_left_behind() {
        let (release_sender, release_receiver) = mpsc::channel::<()>();
        let (done_sender, done_receiver) = mpsc::channel();
        // On a thread of its own, so that a wait without a limit fails the test.
        thread::spawn(move || {
            let disposed = dispose_with_patience(
                move || {
                    let _ = release_receiver.recv();
                },
                || {},
            );
            let _ = done_sender.send(disposed);
        });
        assert_eq!(
            done_receiver.recv_timeout(DISPOSE_PATIENCE + time::Duration::from_secs(30)),
            Ok(false)
        );
        drop(release_sender);
    }

    #[test]
    fn a_disposal_that_ends_is_waited_for() {
        let disposed = Arc::new(AtomicBool::new(false));
        let seen = disposed.clone();
        assert!(dispose_with_patience(
            move || {
                thread::sleep(DISPOSE_PATIENCE / 4);
                seen.store(true, Ordering::SeqCst);
            },
            || {},
        ));
        assert!(disposed.load(Ordering::SeqCst));
    }

    #[test]
    fn a_disposal_that_hangs_is_released() {
        let (release_sender, release_receiver) = mpsc::channel::<()>();
        let (done_sender, done_receiver) = mpsc::channel();
        // Dropping every sender would end the wait too, so one is kept.
        let _kept = release_sender.clone();
        assert!(!dispose_with_patience(
            move || {
                let _ = release_receiver.recv();
                let _ = done_sender.send(());
            },
            move || {
                let _ = release_sender.clone().send(());
            },
        ));
        assert_eq!(done_receiver.recv_timeout(DISPOSE_PATIENCE * 30), Ok(()));
    }

    #[test]
    fn flushing_stops_a_task_that_waits_in_a_queue() {
        gstreamer::init().unwrap();
        let pipeline = gstreamer::Pipeline::new();
        let queue = gstreamer::ElementFactory::make("queue").build().unwrap();
        pipeline.add(&queue).unwrap();
        pipeline.set_state(gstreamer::State::Paused).unwrap();
        let source_pad = queue.static_pad("src").unwrap();
        assert_eq!(source_pad.task_state(), gstreamer::TaskState::Started);
        flush_sink_pads(pipeline.upcast_ref());
        assert_eq!(source_pad.task_state(), gstreamer::TaskState::Paused);
        pipeline.set_state(gstreamer::State::Null).unwrap();
    }
}
