// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! One player: a thread that reads and decodes, and a thread that plays what is decoded.

use std::collections::VecDeque;
use std::ops::Range;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use malloc_size_of::{MallocSizeOf, MallocSizeOfOps};
use servo_base::generic_channel::{self, GenericCallback};
use servo_media::MediaInstanceError;
use servo_media_player::metadata::Metadata;
use servo_media_player::video::VideoFrameRenderer;
use servo_media_player::{
    CodedFrame, FrameChange, PlaybackState, Player, PlayerError, PlayerEvent, SeekLock,
    SeekLockMsg, StreamType, TrackConfig,
};
use servo_media_streams::registry::MediaStreamId;
use servo_media_traits::MediaInstance;
use symphonia::core::codecs::CodecParameters;
use symphonia::core::errors::{Error, SeekErrorKind};
use symphonia::core::formats::Track;

use crate::frames::{Coded, decode_frames};
use crate::reader::{Reader, TimedPacket};
use crate::sound::{CHANNELS, RATE, SoundDecoder};
use crate::source::{ByteQueue, ByteSource, Fetcher, HELD_LIMIT};
use crate::video::{self, VideoQueue};

/// Decoded frames that are held ahead: 2 s.
const AHEAD: usize = 2 * RATE as usize;
/// Frames that are handed to the output at once: 10 ms.
const BLOCK: usize = RATE as usize / 100;
/// Frames between two reports of the position: 100 ms.
const REPORT_EVERY: usize = RATE as usize / 10;
/// Packets in a row that may be broken before the resource is given up.
const BROKEN_PACKETS: usize = 100;
/// Seconds of a WebM file that are decoded before the place of a seek, and not played: Opus
/// needs 80 ms to settle.
const PRE_ROLL: f64 = 0.2;
/// A declared length that is this near to what was decoded is kept.
const LENGTH_SLACK: f64 = 0.05;
/// The most silence that is made at once, where pictures have no sound beside them.
const SILENCE_PIECE: f64 = 0.5;
/// Pictures that are read this far past the sound show that the sound is over, or has a gap.
const SOUND_LEAD: f64 = 10.;
/// A gap in the sound beside pictures that is longer than this is played as silence. A shorter
/// one is not told apart from the sound that the resampler still holds.
const SOUND_GAP: f64 = 0.5;

/// Where the sound goes.
pub trait Output: Send {
    /// Takes interleaved stereo frames at [`RATE`], and returns when the next are wanted.
    fn write(&mut self, frames: &[f32]);
}

/// No device: the samples are taken at the pace of one, and dropped.
#[derive(Default)]
pub struct Pace {
    next: Option<Instant>,
}

impl Output for Pace {
    fn write(&mut self, frames: &[f32]) {
        let now = Instant::now();
        // After a pause, and after a machine that slept, the pace begins anew.
        let from = self
            .next
            .filter(|next| now.saturating_duration_since(*next) < Duration::from_millis(100))
            .unwrap_or(now);
        let next =
            from + Duration::from_secs_f64((frames.len() / CHANNELS) as f64 / f64::from(RATE));
        thread::sleep(next.saturating_duration_since(now));
        self.next = Some(next);
    }
}

/// The place in the resource of the sound that was last handed to the output, in seconds. A
/// thread that shows pictures follows it.
#[derive(Clone, Default)]
pub struct SoundClock(Arc<AtomicU64>);

impl SoundClock {
    pub fn now(&self) -> f64 {
        f64::from_bits(self.0.load(Ordering::Relaxed))
    }

    fn set(&self, seconds: f64) {
        self.0.store(seconds.to_bits(), Ordering::Relaxed);
    }
}

#[derive(Default)]
pub struct Options {
    /// Compressed bytes held; 0 is [`HELD_LIMIT`].
    pub held_limit: usize,
    /// Where pictures go. Without one, none is decoded.
    pub renderer: Option<Arc<Mutex<dyn VideoFrameRenderer>>>,
    #[cfg(test)]
    pub panic_in_decoder: bool,
    #[cfg(all(test, feature = "media-video-in-page-process"))]
    pub hooks: video::Hooks,
    /// Called when a seek has opened the resource again, before it seeks in it.
    #[cfg(test)]
    pub opened_again: Option<Box<dyn FnMut() + Send>>,
}

pub(crate) struct Chunk {
    /// The place in the resource of the first frame.
    pub start: f64,
    pub frames: Vec<f32>,
}

pub(crate) struct State {
    /// The frames of a [`StreamType::Frames`] player.
    pub coded: Coded,
    pub(crate) playing: bool,
    muted: bool,
    context_muted: bool,
    suspended: bool,
    track_off: bool,
    volume: f64,
    rate: f64,
    pub queue: VecDeque<Chunk>,
    /// The frame of the first chunk that is played next. It has a fraction when the speed is
    /// not 1.
    cursor: f64,
    pub queued: usize,
    /// A seek that the decoder has not taken up.
    pub seek: Option<f64>,
    /// Counts the seeks, so that what was played before one is not reported after it.
    seeks: u64,
    /// A seek whose place has not been reached yet. No picture is shown until it is.
    pub(crate) seeking: bool,
    /// The coded pictures that wait for their time.
    pub(crate) video: VideoQueue,
    has_video: bool,
    pub(crate) opened: bool,
    pub(crate) duration: Option<f64>,
    /// Where the decoded sound ends, once all of it is in the queue.
    pub(crate) end: Option<f64>,
    pub(crate) end_told: bool,
    pub(crate) closed: bool,
}

impl Default for State {
    fn default() -> Self {
        Self {
            coded: Coded::default(),
            playing: false,
            muted: false,
            context_muted: false,
            suspended: false,
            track_off: false,
            volume: 1.,
            rate: 1.,
            queue: VecDeque::new(),
            cursor: 0.,
            queued: 0,
            seek: None,
            seeks: 0,
            seeking: false,
            video: VideoQueue::default(),
            has_video: false,
            opened: false,
            duration: None,
            end: None,
            end_told: false,
            closed: false,
        }
    }
}

impl State {
    /// What was said to be the end is not: frames have come or gone.
    fn open_again(&mut self) {
        self.coded.ended = false;
        self.end = None;
        self.end_told = false;
    }

    fn gain(&self) -> f32 {
        if self.muted || self.context_muted || self.track_off {
            0.
        } else {
            self.volume.clamp(0., 1.) as f32
        }
    }

    fn can_play(&self) -> bool {
        self.seek.is_none() &&
            self.playing &&
            !self.suspended &&
            self.rate > 0. &&
            (self.queued > 0 || self.end.is_some() && !self.end_told)
    }

    /// Takes the next frames for the output out of the queue, and says where they end.
    fn take_block(&mut self, block: &mut Vec<f32>) -> f64 {
        block.clear();
        let gain = self.gain();
        let mut position = 0.;
        while block.len() < BLOCK * CHANNELS {
            let Some(chunk) = self.queue.front() else {
                break;
            };
            let frames = chunk.frames.len() / CHANNELS;
            let at = self.cursor as usize;
            if at >= frames {
                self.cursor -= frames as f64;
                self.queued -= frames;
                self.queue.pop_front();
                continue;
            }
            block.extend_from_slice(&chunk.frames[at * CHANNELS..(at + 1) * CHANNELS]);
            let from = block.len() - CHANNELS;
            for sample in &mut block[from..] {
                *sample *= gain;
            }
            self.cursor += self.rate;
            position = chunk.start + self.cursor.min(frames as f64) / f64::from(RATE);
        }
        // A chunk that is used up goes now, so that the queue says that it is empty.
        while let Some(chunk) = self.queue.front() {
            let frames = chunk.frames.len() / CHANNELS;
            if (self.cursor as usize) < frames {
                break;
            }
            self.cursor -= frames as f64;
            self.queued -= frames;
            self.queue.pop_front();
        }
        position
    }
}

pub(crate) struct Shared {
    state: Mutex<State>,
    pub(crate) changed: Condvar,
    bytes: Arc<ByteQueue>,
    events: GenericCallback<PlayerEvent>,
    pub(crate) clock: SoundClock,
}

impl Shared {
    pub(crate) fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn wait<'a>(&self, state: MutexGuard<'a, State>) -> MutexGuard<'a, State> {
        self.changed
            .wait(state)
            .unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn send(&self, event: PlayerEvent) {
        if let Err(error) = self.events.send(event) {
            log::debug!("A media element is gone: {error:?}");
        }
    }

    fn close(&self) {
        let mut state = self.lock();
        state.closed = true;
        state.queue = VecDeque::new();
        state.queued = 0;
        state.video.clear();
        self.bytes.close();
        self.changed.notify_all();
    }

    pub(crate) fn fail(&self, why: String) {
        if self.lock().closed {
            return;
        }
        log::warn!("A media resource cannot be played: {why}");
        self.close();
        self.send(PlayerEvent::Error(why));
    }

    pub fn state_event(playing: bool) -> PlayerEvent {
        PlayerEvent::StateChanged(if playing {
            PlaybackState::Playing
        } else {
            PlaybackState::Paused
        })
    }
}

/// Asks the media element for another part of the resource.
impl Fetcher for Shared {
    fn fetch(&self, queue: &ByteQueue, offset: u64) -> bool {
        let Some((lock_channel, answer)) = generic_channel::channel::<SeekLockMsg>() else {
            return false;
        };
        self.send(PlayerEvent::SeekData(offset, SeekLock { lock_channel }));
        // An element that is gone drops the sender, and that ends the wait.
        let Ok((fetched, acknowledge)) = answer.recv() else {
            return false;
        };
        // The element waits for this, and pushes nothing until it is told that data is wanted.
        if fetched {
            queue.restart_at(offset);
        }
        let _ = acknowledge.send(());
        if fetched {
            self.send(PlayerEvent::NeedData);
        }
        fetched
    }
}

fn sound_of(track: &Track) -> Option<(u32, Option<f64>)> {
    let Some(CodecParameters::Audio(parameters)) = &track.codec_params else {
        return None;
    };
    let from_frames = track
        .num_frames
        .zip(parameters.sample_rate.filter(|rate| *rate > 0))
        .map(|(frames, rate)| frames as f64 / f64::from(rate));
    let from_ticks = track
        .time_base
        .zip(track.duration)
        .and_then(|(base, duration)| base.calc_duration(duration))
        .map(|time| time.as_secs_f64());
    Some((
        track.id,
        from_ticks.or(from_frames).filter(|length| *length > 0.),
    ))
}

/// Reads the resource from its start.
fn open(shared: &Arc<Shared>) -> symphonia::core::errors::Result<Reader> {
    let source = ByteSource::new(shared.bytes.clone(), shared.clone()).skip_id3v2()?;
    Reader::open(Box::new(source))
}

#[cfg_attr(not(test), allow(unused_variables))]
fn decode(shared: &Arc<Shared>, options: &mut Options) -> Result<(), String> {
    let mut reader = open(shared).map_err(|error| error.to_string())?;
    let video = options
        .renderer
        .as_ref()
        .and_then(|_| video::track(reader.tracks()));
    let sound = reader.tracks().iter().find_map(sound_of);
    if sound.is_none() && video.is_none() {
        return Err("there is no sound track".to_owned());
    }
    let length = sound
        .and_then(|(_, length)| length)
        .into_iter()
        .chain(video.as_ref().and_then(|video| video.length))
        .reduce(f64::max)
        .or_else(|| reader.length());
    let mut decoder = match sound {
        Some((id, _)) => {
            let track = reader.track(id).ok_or("there is no sound track")?;
            match SoundDecoder::new(track) {
                Ok(decoder) => Some(decoder),
                // A video whose sound is not decoded plays without it.
                Err(_) if video.is_some() => None,
                Err(why) => return Err(why),
            }
        },
        None => None,
    };
    // The track that the sound comes from, if one is decoded.
    let sound_id = sound.filter(|_| decoder.is_some()).map(|(id, _)| id);
    // The track that a seek is asked of.
    let id = sound_id
        .or(video.as_ref().map(|video| video.id))
        .ok_or("there is no sound track")?;
    // A WebM file, and one with pictures, is not asked to seek: what comes before the place is
    // read and passed over, and the pictures from the last key frame before it are kept.
    let passes_over = |reader: &Reader| reader.is_webm() || video.is_some();

    let playing = {
        let mut state = shared.lock();
        state.opened = true;
        state.duration = length;
        state.has_video = video.is_some();
        state.playing
    };
    let seekable = shared.bytes.can_seek();
    shared.send(PlayerEvent::MetadataUpdated(Metadata {
        duration: length.map(Duration::from_secs_f64),
        width: video.as_ref().map_or(0, |video| video.width),
        height: video.as_ref().map_or(0, |video| video.height),
        format: String::new(),
        is_seekable: seekable,
        video_tracks: video.iter().map(|_| String::new()).collect(),
        audio_tracks: sound_id.iter().map(|_| String::new()).collect(),
        is_live: false,
        title: None,
    }));
    shared.send(Shared::state_event(playing));
    // After the metadata, so that no picture comes before it.
    if video.is_some() &&
        let Some(renderer) = &options.renderer
    {
        #[cfg(all(test, feature = "media-video-in-page-process"))]
        {
            shared.lock().video.hooks = options.hooks;
        }
        video::spawn(shared.clone(), renderer.clone())?;
    }

    // Where the next decoded frame is in the resource.
    let mut next_time: Option<f64> = None;
    // Where a seek goes, until the first sound from there is there.
    let mut target: Option<f64> = None;
    // The time of the last packet that a seek passed over.
    let mut passed: Option<f64> = None;
    // Where the last picture that was read ends.
    let mut video_end: f64 = 0.;
    // All of the file has been read.
    let mut ended = false;
    // A sound packet that comes after a gap: the silence of the gap is made before it.
    let mut held: Option<TimedPacket> = None;
    // Where the last sound packet ends, by what was decoded of it: a file may count the gap
    // after a packet to its length.
    let mut sound_end: Option<f64> = None;
    let mut broken = 0;
    let mut samples = Vec::new();
    loop {
        // The frames of silence that are to be made before anything more is read: up to the end
        // of the pictures, once the sound is over.
        // Or up to the sound packet after a gap.
        let due = match sound_id {
            _ if held.is_some() => held.as_ref().and_then(|read| read.time).unwrap_or(0.),
            Some(_) if !ended => video_end - SOUND_LEAD,
            _ => video_end,
        };
        let silence = next_time.map_or(0, |time| {
            ((due - time).clamp(0., SILENCE_PIECE) * f64::from(RATE)).round() as usize
        });
        let seek = {
            let mut state = shared.lock();
            while !state.closed &&
                state.seek.is_none() &&
                (state.end.is_some() ||
                    state.queued >= AHEAD ||
                    !ended && silence == 0 && state.video.holds_reader(state.queued > 0))
            {
                state = shared.wait(state);
            }
            if state.closed {
                return Ok(());
            }
            let seek = state.seek.take();
            if seek.is_some() {
                shared.bytes.interrupt(false);
            }
            seek
        };
        if let Some(to) = seek {
            if let Some(decoder) = &mut decoder {
                decoder.reset();
            }
            // Not every reader says that it cannot go back: some go on from where they are.
            let behind = !shared.bytes.can_seek() && next_time.is_none_or(|time| to < time);
            next_time = None;
            passed = None;
            video_end = 0.;
            ended = false;
            held = None;
            sound_end = None;
            target = Some(to);
            let sought = if behind || reader.seeks_only_when_new() || video.is_some() {
                Err(Error::SeekError(SeekErrorKind::ForwardOnly))
            } else {
                reader.seek(id, to)
            };
            let sought = match sought {
                // Opened again, the reader is at the start, and knows the resource as it is
                // now: an Ogg reader that was opened before all of it was there cannot seek.
                Err(Error::DecodeError(_) | Error::SeekError(SeekErrorKind::ForwardOnly)) => {
                    let mut again = || {
                        let opened = open(shared)?;
                        #[cfg(test)]
                        if let Some(called) = &mut options.opened_again {
                            called();
                        }
                        reader = opened;
                        // See `passes_over`.
                        if passes_over(&reader) {
                            Ok(())
                        } else {
                            reader.seek(id, to)
                        }
                    };
                    let knew = shared.bytes.can_seek();
                    match again() {
                        // The last bytes came between the opening and the seek: the reader
                        // was opened without the end, and the source says now that it can seek.
                        Err(Error::DecodeError(_)) if !knew && shared.bytes.can_seek() => again(),
                        sought => sought,
                    }
                },
                sought => sought,
            };
            match sought {
                Ok(()) => {},
                Err(_) if shared.lock().seek.is_some() => continue,
                // Past the end, past where the file breaks off, or in the next link of a
                // chain: there is nothing to play from there.
                Err(error)
                    if matches!(error, Error::SeekError(_) | Error::ResetRequired) ||
                        matches!(&error, Error::IoError(io)
                            if io.kind() == std::io::ErrorKind::UnexpectedEof) =>
                {
                    target = None;
                    shared.lock().seeking = false;
                    shared.send(PlayerEvent::SeekDone(to));
                    // Not in the call below: the lock would still be held inside it.
                    let end = shared.lock().duration.unwrap_or(to);
                    finish(shared, end);
                    continue;
                },
                Err(error) => return Err(error.to_string()),
            }
        }

        // A seek has made what was counted above void.
        let silence = if seek.is_some() { 0 } else { silence };
        samples.clear();
        let mut at_end = false;
        // Nothing is left to read or to make.
        let mut last = false;
        if silence > 0 {
            samples.resize(silence * CHANNELS, 0.);
        } else if ended {
            last = true;
        } else {
            let next = match held.take() {
                Some(read) => Ok(Some(read)),
                None => reader.next_packet(),
            };
            match next {
                Ok(Some(read)) => {
                    let track = read.packet.track_id;
                    let pictures = video.as_ref().is_some_and(|video| video.id == track);
                    if pictures {
                        let time = read.time.unwrap_or(video_end);
                        video_end = video_end.max(time + read.duration.unwrap_or(0.));
                        let mut state = shared.lock();
                        // What was read before a seek is not shown after it.
                        if state.seek.is_none() {
                            state
                                .video
                                .push(time, read.key, &read.packet.data, shared.clock.now());
                            shared.changed.notify_all();
                        }
                        drop(state);
                        // A seek to a place past the sound finds pictures only.
                        if sound_id.is_some() {
                            if next_time.is_none() {
                                next_time = target.filter(|to| *to < video_end - SOUND_LEAD);
                            }
                            continue;
                        }
                    } else if sound_id != Some(track) {
                        continue;
                    }
                    let before_the_place = target.zip(read.time).is_some_and(|(to, time)| {
                        time + read.duration.unwrap_or(0.) < to - PRE_ROLL
                    });
                    if passes_over(&reader) && before_the_place {
                        passed = read.time;
                        continue;
                    }
                    // The pictures follow the sound's clock, so a gap takes its time.
                    if !pictures &&
                        video.is_some() &&
                        let Some((time, next)) = read.time.zip(next_time) &&
                        time - sound_end.map_or(next, |end| end.max(next)) > SOUND_GAP
                    {
                        held = Some(read);
                        continue;
                    }
                    #[cfg(test)]
                    assert!(!options.panic_in_decoder, "wanted");
                    if next_time.is_none() {
                        next_time = Some(read.time.or(target).unwrap_or(0.).max(0.));
                    }
                    match &mut decoder {
                        Some(decoder) if !pictures => {
                            let decoded = decoder.decode(&read.packet, &mut samples)?;
                            let length = (samples.len() / CHANNELS) as f64 / f64::from(RATE);
                            sound_end = read.time.map(|time| time + length);
                            if decoded {
                                broken = 0;
                            } else {
                                broken += 1;
                                if broken > BROKEN_PACKETS {
                                    return Err("the resource is broken".to_owned());
                                }
                            }
                        },
                        // Without sound, the pictures make the silence that the clock follows.
                        _ => continue,
                    }
                },
                Ok(None) => at_end = true,
                // A file that breaks off plays as far as it goes.
                Err(Error::IoError(error)) if error.kind() == std::io::ErrorKind::UnexpectedEof => {
                    at_end = true;
                },
                // The next link of a chain of streams has tracks of its own, and is not played.
                Err(Error::ResetRequired) => at_end = true,
                // A seek that came while the reader waited for bytes.
                Err(_) if shared.lock().seek.is_some() => continue,
                Err(error) => return Err(error.to_string()),
            }
        }
        if at_end {
            ended = true;
            if let Some(decoder) = &mut decoder {
                decoder.finish(&mut samples)?;
            }
            // No sound was played from here: the silence begins at the place that was asked for.
            if next_time.is_none() && video_end > 0. {
                next_time = match target {
                    Some(to) => Some(to).filter(|to| *to < video_end),
                    None => Some(0.),
                };
            }
        }

        let mut start = next_time.unwrap_or(0.);
        next_time =
            next_time.map(|time| time + (samples.len() / CHANNELS) as f64 / f64::from(RATE));
        if let Some(to) = target {
            // The reader went to a packet before the place that was asked for.
            let before = ((to - start) * f64::from(RATE)).round().max(0.) as usize;
            let dropped = before.min(samples.len() / CHANNELS);
            samples.drain(..dropped * CHANNELS);
            start += dropped as f64 / f64::from(RATE);
            if !samples.is_empty() || last {
                target = None;
                // Said before the sound is queued, so that no position comes before it.
                let mut state = shared.lock();
                if state.seek.is_none() {
                    state.seeking = false;
                    drop(state);
                    shared.send(PlayerEvent::SeekDone(to));
                }
            }
        }
        {
            let mut state = shared.lock();
            // What was decoded before a seek is not played after it.
            if state.seek.is_some() {
                continue;
            }
            if !samples.is_empty() {
                state.queued += samples.len() / CHANNELS;
                state.queue.push_back(Chunk {
                    start,
                    frames: std::mem::take(&mut samples),
                });
                shared.changed.notify_all();
            }
        }
        if last {
            // A seek can find the end at once, with no packet that says where it is.
            let end = next_time
                .or(shared.lock().duration)
                .or(passed)
                .unwrap_or(start);
            finish(shared, end);
        }
    }
}

fn finish(shared: &Shared, end: f64) {
    let mut state = shared.lock();
    if state.seek.is_none() {
        state.end = Some(end);
        shared.changed.notify_all();
    }
}

fn play(shared: &Shared, mut output: Box<dyn Output>) {
    let mut block = Vec::new();
    let mut since_report = 0;
    loop {
        let mut state = shared.lock();
        while !state.closed && !state.can_play() {
            state = shared.wait(state);
        }
        if state.closed {
            return;
        }
        if state.queued == 0 {
            let Some(end) = state.end else {
                continue;
            };
            state.end_told = true;
            let declared = state.duration;
            let length = declared
                .filter(|length| (length - end).abs() <= LENGTH_SLACK)
                .unwrap_or(end);
            state.duration = Some(length);
            drop(state);
            // The length first: the element ends when the position reaches it.
            let length_time = Duration::from_secs_f64(length.max(0.));
            if declared != Some(length) {
                shared.send(PlayerEvent::DurationChanged(Some(length_time)));
            }
            let last = length_time.as_secs_f64();
            shared.clock.set(last);
            shared.send(PlayerEvent::PositionChanged(last));
            shared.send(PlayerEvent::EndOfStream);
            continue;
        }
        let seeks = state.seeks;
        let mut position = state.take_block(&mut block);
        if let Some(length) = state.duration {
            position = position.min(length);
        }
        // The decoder may go on.
        shared.changed.notify_all();
        drop(state);
        if block.is_empty() {
            continue;
        }
        output.write(&block);
        if shared.lock().seeks != seeks {
            since_report = 0;
            continue;
        }
        shared.clock.set(position);
        since_report += block.len() / CHANNELS;
        if since_report >= REPORT_EVERY {
            since_report = 0;
            shared.send(PlayerEvent::PositionChanged(position));
        }
    }
}

static NEXT_ID: AtomicUsize = AtomicUsize::new(1);

/// The handle on a player. Its threads end when it is stopped or dropped.
pub struct RustPlayer {
    id: usize,
    shared: Arc<Shared>,
}

impl RustPlayer {
    pub fn new(
        stream_type: StreamType,
        events: GenericCallback<PlayerEvent>,
        output: Box<dyn Output>,
        options: Options,
    ) -> Self {
        let limit = match options.held_limit {
            0 => HELD_LIMIT,
            limit => limit,
        };
        let shared = Arc::new(Shared {
            state: Mutex::default(),
            changed: Condvar::new(),
            bytes: Arc::new(ByteQueue::new(limit)),
            events,
            clock: SoundClock::default(),
        });
        let player = Self {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            shared: shared.clone(),
        };
        if stream_type == StreamType::Stream {
            shared.fail("media streams are not played".to_owned());
            return player;
        }
        // Frames come when the caller has them: nothing is asked for.
        if stream_type != StreamType::Frames {
            shared.send(PlayerEvent::NeedData);
        }
        let decoding = shared.clone();
        let mut options = options;
        let decoder = thread::Builder::new()
            .name("MediaDecode".to_owned())
            .spawn(move || {
                // The decoders are written by others: a panic of one ends its player only.
                let run = || match stream_type {
                    StreamType::Frames => decode_frames(&decoding),
                    _ => decode(&decoding, &mut options),
                };
                match pixels::catch_decoder_panic(run) {
                    Some(Ok(())) => {},
                    Some(Err(why)) => decoding.fail(why),
                    None => decoding.fail("the decoder panicked".to_owned()),
                }
            });
        let playing = shared.clone();
        let player_thread = thread::Builder::new()
            .name("MediaPlay".to_owned())
            .spawn(move || play(&playing, output));
        if decoder.is_err() || player_thread.is_err() {
            shared.fail("no thread for the player".to_owned());
        }
        player
    }

    pub fn clock(&self) -> SoundClock {
        self.shared.clock.clone()
    }

    /// A handle that mutes and suspends the player, for as long as it lives.
    pub fn control(&self) -> Control {
        Control(Arc::downgrade(&self.shared))
    }

    fn change(&self, change: impl FnOnce(&mut State)) {
        change(&mut self.shared.lock());
        self.shared.changed.notify_all();
    }

    fn set_playing(&self, playing: bool) {
        let opened = {
            let mut state = self.shared.lock();
            state.playing = playing;
            state.opened && !state.closed
        };
        self.shared.changed.notify_all();
        if opened {
            self.shared.send(Shared::state_event(playing));
        }
    }
}

/// See [`RustPlayer::control`].
pub struct Control(std::sync::Weak<Shared>);

impl Control {
    pub fn is_gone(&self) -> bool {
        self.0.strong_count() == 0
    }

    #[expect(clippy::fn_params_excessive_bools)]
    pub fn set_context(&self, muted: bool, suspended: bool) {
        if let Some(shared) = self.0.upgrade() {
            let mut state = shared.lock();
            state.context_muted = muted;
            state.suspended = suspended;
            shared.changed.notify_all();
        }
    }
}

impl Drop for RustPlayer {
    fn drop(&mut self) {
        self.shared.close();
    }
}

impl MallocSizeOf for RustPlayer {
    fn size_of(&self, _: &mut MallocSizeOfOps) -> usize {
        let state = self.shared.lock();
        self.shared.bytes.held() +
            state.coded.bytes() +
            state.queued * CHANNELS * size_of::<f32>() +
            state.video.held()
    }
}

impl MediaInstance for RustPlayer {
    fn get_id(&self) -> usize {
        self.id
    }

    fn mute(&self, muted: bool) -> Result<(), MediaInstanceError> {
        self.change(|state| state.context_muted = muted);
        Ok(())
    }

    fn suspend(&self) -> Result<(), MediaInstanceError> {
        self.change(|state| state.suspended = true);
        Ok(())
    }

    fn resume(&self) -> Result<(), MediaInstanceError> {
        self.change(|state| state.suspended = false);
        Ok(())
    }
}

impl Player for RustPlayer {
    fn play(&self) -> Result<(), PlayerError> {
        self.set_playing(true);
        Ok(())
    }

    fn pause(&self) -> Result<(), PlayerError> {
        self.set_playing(false);
        Ok(())
    }

    fn paused(&self) -> bool {
        !self.shared.lock().playing
    }

    fn can_resume(&self) -> bool {
        true
    }

    fn stop(&self) -> Result<(), PlayerError> {
        self.shared.close();
        Ok(())
    }

    fn seek(&self, time: f64) -> Result<(), PlayerError> {
        if !time.is_finite() || time < 0. {
            return Err(PlayerError::SeekOutOfRange);
        }
        self.change(|state| {
            state.seek = Some(time);
            state.seeks += 1;
            state.seeking = true;
            state.video.clear();
            state.queue.clear();
            state.queued = 0;
            state.cursor = 0.;
            state.end = None;
            state.end_told = false;
            self.shared.clock.set(time);
            // A decoder that waits for bytes takes the seek up first. One that has not opened
            // the resource yet must read on.
            if state.opened {
                self.shared.bytes.interrupt(true);
            }
        });
        Ok(())
    }

    fn seekable(&self) -> Vec<Range<f64>> {
        let state = self.shared.lock();
        match state.duration {
            Some(length) if state.opened && self.shared.bytes.can_seek() => vec![Range {
                start: 0.,
                end: length,
            }],
            _ => Vec::new(),
        }
    }

    fn set_mute(&self, muted: bool) -> Result<(), PlayerError> {
        self.change(|state| state.muted = muted);
        Ok(())
    }

    fn muted(&self) -> bool {
        self.shared.lock().muted
    }

    fn set_volume(&self, volume: f64) -> Result<(), PlayerError> {
        self.change(|state| state.volume = volume);
        Ok(())
    }

    fn volume(&self) -> f64 {
        self.shared.lock().volume
    }

    fn set_input_size(&self, size: u64) -> Result<(), PlayerError> {
        self.shared.bytes.set_size(size);
        Ok(())
    }

    fn set_seekable(&self, seekable: bool) -> Result<(), PlayerError> {
        self.shared.bytes.set_has_ranges(seekable);
        Ok(())
    }

    fn set_download_buffering_enabled(&self, _: bool) -> Result<(), PlayerError> {
        Ok(())
    }

    /// The speed changes the pitch too. Playing backwards is not done.
    fn set_playback_rate(&self, playback_rate: f64) -> Result<(), PlayerError> {
        if !playback_rate.is_finite() || playback_rate < 0. {
            return Err(PlayerError::Backend("the speed is not played".to_owned()));
        }
        self.change(|state| state.rate = playback_rate);
        Ok(())
    }

    fn playback_rate(&self) -> f64 {
        self.shared.lock().rate
    }

    fn push_data(&self, data: Vec<u8>) -> Result<(), PlayerError> {
        if self.shared.lock().closed {
            return Ok(());
        }
        self.shared.bytes.push(&data)
    }

    fn has_room(&self) -> bool {
        self.shared.bytes.has_room()
    }

    fn end_of_stream(&self) -> Result<(), PlayerError> {
        self.shared.bytes.end_of_stream();
        self.change(|state| state.coded.end());
        Ok(())
    }

    fn add_track(&self, track: u32, config: TrackConfig) -> Result<(), PlayerError> {
        crate::frames::add_track(&self.shared, track, config)
    }

    fn remove_track(&self, track: u32) {
        self.change(|state| {
            state.coded.remove_track(track);
        });
    }

    fn append_frames(&self, track: u32, frames: Vec<CodedFrame>) {
        self.change(|state| {
            if state.coded.append(track, frames) {
                state.open_again();
            }
        });
    }

    fn change_frames(&self, track: u32, changes: &[FrameChange]) {
        self.change(|state| {
            if state.coded.change(track, changes) {
                state.open_again();
            }
        });
    }

    fn set_duration(&self, duration: Option<f64>) {
        self.change(|state| {
            // A page or a file may name a length that no `Duration` holds.
            state.duration = duration.filter(|length| Duration::try_from_secs_f64(*length).is_ok());
        });
    }

    fn buffered(&self) -> Vec<Range<f64>> {
        let (length, opened) = {
            let state = self.shared.lock();
            (state.duration, state.opened)
        };
        match (length, self.shared.bytes.held_part()) {
            (Some(length), Some((from, to))) if opened && to > from => vec![Range {
                start: from * length,
                end: to * length,
            }],
            _ => Vec::new(),
        }
    }

    fn set_stream(&self, _: &MediaStreamId, _: bool) -> Result<(), PlayerError> {
        Err(PlayerError::SetStreamFailed)
    }

    fn render_use_gl(&self) -> bool {
        false
    }

    fn set_audio_track(&self, stream_index: i32, enabled: bool) -> Result<(), PlayerError> {
        if stream_index != 0 {
            return Err(PlayerError::SetTrackFailed);
        }
        self.change(|state| state.track_off = !enabled);
        Ok(())
    }

    fn set_video_track(&self, stream_index: i32, enabled: bool) -> Result<(), PlayerError> {
        let mut state = self.shared.lock();
        if stream_index != 0 || !state.has_video {
            return Err(PlayerError::SetTrackFailed);
        }
        state.video.set_off(!enabled);
        self.shared.changed.notify_all();
        Ok(())
    }
}

#[cfg(test)]
#[path = "player_tests.rs"]
mod tests;
