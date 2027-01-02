// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The pictures of one player: a queue of coded pictures that the reader of the file fills, and
//! a thread that decodes them and hands each to the element when the sound's clock reaches it.
//!
//! A tab that is hidden decodes nothing. The queue drops what is before the last key frame whose
//! time has come, so one that is shown again has no more than that to catch up with.
//!
//! The queue holds what the decoder has not had. While that is much, the reader of the file
//! waits ([`VideoQueue::holds_reader`]).

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use malloc_size_of_derive::MallocSizeOf;
use servo_media_av1::{Decoder, Picture};
use servo_media_player::PlayerEvent;
use servo_media_player::video::{Buffer, VideoFrame, VideoFrameData, VideoFrameRenderer};
use symphonia::core::codecs::CodecParameters;
use symphonia::core::codecs::video::well_known::CODEC_ID_AV1;
use symphonia::core::formats::Track;

use crate::player::Shared;

/// Coded pictures that one player holds.
const QUEUE_LIMIT: usize = 64 * 1024 * 1024;
/// With more than this that the decoder has not had, the reader waits.
const HOLD_LIMIT: usize = 16 * 1024 * 1024;
/// While playing, a late picture is shown if none was for this long: else a decoder that is
/// slower than the film would show none.
const LATE: Duration = Duration::from_millis(250);
/// Decoded pictures that are held ahead of the clock.
const AHEAD: usize = 3;
/// Packets in a row that may be broken before the resource is given up.
const BROKEN_PACKETS: usize = 100;
const MICROSECONDS: f64 = 1_000_000.;

/// The video track that is shown.
pub struct VideoTrack {
    pub id: u32,
    pub width: u32,
    pub height: u32,
    pub length: Option<f64>,
}

/// The first AV1 track.
pub fn track(tracks: &[Track]) -> Option<VideoTrack> {
    tracks.iter().find_map(|track| {
        let Some(CodecParameters::Video(video)) = &track.codec_params else {
            return None;
        };
        if video.codec != CODEC_ID_AV1 {
            return None;
        }
        let length = track
            .time_base
            .zip(track.duration)
            .and_then(|(base, duration)| base.calc_duration(duration))
            .map(|time| time.as_secs_f64())
            .filter(|length| *length > 0.);
        Some(VideoTrack {
            id: track.id,
            width: video.width?.into(),
            height: video.height?.into(),
            length,
        })
    })
}

struct Coded {
    time: f64,
    key: bool,
    data: Arc<[u8]>,
}

/// What a test changes in the thread of the pictures.
#[cfg(test)]
#[derive(Clone, Copy, Default)]
pub struct Hooks {
    /// Time that each packet takes the decoder.
    pub decode_delay: Duration,
    /// The first call for the last pictures fails.
    pub fail_drain: bool,
    /// Takes the place of [`HOLD_LIMIT`].
    pub hold_limit: Option<usize>,
}

/// The coded pictures that the decoder has not had, in the order in which they are decoded.
#[derive(Default)]
pub struct VideoQueue {
    packets: VecDeque<Coded>,
    bytes: usize,
    /// A key frame has come, and nothing is missing after it: other frames are taken.
    started: bool,
    /// Counts the times that the decoder has to forget what it was given.
    generation: u64,
    /// The element has no video track selected.
    off: bool,
    /// The tab is hidden.
    hidden: bool,
    /// The decoder has its pictures ahead, and takes no more before the clock goes on.
    full: bool,
    #[cfg(test)]
    pub hooks: Hooks,
}

impl VideoQueue {
    /// Adds the next packet of the track. `now` is the clock.
    pub fn push(&mut self, time: f64, key: bool, data: &[u8], now: f64) {
        if !self.started && !key {
            return;
        }
        self.started = true;
        self.bytes += data.len();
        self.packets.push_back(Coded {
            time,
            key,
            data: data.into(),
        });
        self.prune(now);
        // A group of pictures that does not fit goes, and decoding starts at the next one.
        if self.bytes > QUEUE_LIMIT {
            while self.bytes > QUEUE_LIMIT || self.packets.front().is_some_and(|packet| !packet.key)
            {
                self.drop_front(1);
            }
            self.started = !self.packets.is_empty();
        }
    }

    /// Drops what is before the last key frame whose time has come.
    fn prune(&mut self, now: f64) {
        let last_key = self
            .packets
            .iter()
            .rposition(|packet| packet.key && packet.time <= now);
        if let Some(count) = last_key {
            self.drop_front(count);
        }
    }

    /// Drops packets that the decoder has not had: it starts anew.
    fn drop_front(&mut self, count: usize) {
        if count == 0 {
            return;
        }
        for packet in self.packets.drain(..count) {
            self.bytes -= packet.data.len();
        }
        self.generation += 1;
    }

    pub fn clear(&mut self) {
        self.packets.clear();
        self.bytes = 0;
        self.started = false;
        self.generation += 1;
    }

    pub fn set_off(&mut self, off: bool) {
        self.off = off;
    }

    pub fn held(&self) -> usize {
        self.bytes
    }

    /// Whether the reader of the file is to wait. Not when nothing would end the wait: a decoder
    /// that waits for the clock needs sound, which the reader may have to read first.
    pub fn holds_reader(&self, sound_queued: bool) -> bool {
        #[cfg(test)]
        let limit = self.hooks.hold_limit.unwrap_or(HOLD_LIMIT);
        #[cfg(not(test))]
        let limit = HOLD_LIMIT;
        self.bytes > limit && !self.off && !self.hidden && (sound_queued || !self.full)
    }

    fn take_next(&mut self) -> Option<Coded> {
        let packet = self.packets.pop_front()?;
        self.bytes -= packet.data.len();
        Some(packet)
    }

    fn next_time(&self) -> Option<f64> {
        self.packets.front().map(|packet| packet.time)
    }
}

/// A picture as paint takes it. The element is handed these very bytes: nothing is copied again.
#[derive(MallocSizeOf)]
struct Bgra(#[conditional_malloc_size_of] Arc<Vec<u8>>);

impl Buffer for Bgra {
    fn to_vec(&self) -> Option<VideoFrameData> {
        Some(VideoFrameData::Raw(self.0.clone()))
    }
}

/// How the samples of a picture become red, green and blue, in 16.16 fixed point.
pub(crate) struct Colour {
    black: i32,
    luma: i32,
    red_v: i32,
    green_u: i32,
    green_v: i32,
    blue_u: i32,
}

impl Colour {
    /// `matrix` is the number of ITU-T H.273. A file that names none is taken for BT.709 from
    /// 720 rows on, and for BT.601 below.
    pub(crate) fn new(matrix: u32, full_range: bool, height: usize) -> Self {
        let (red, blue) = match matrix {
            1 => (0.2126, 0.0722),
            9 | 10 => (0.2627, 0.0593),
            4..=7 => (0.299, 0.114),
            _ if height >= 720 => (0.2126, 0.0722),
            _ => (0.299, 0.114),
        };
        let green = 1. - red - blue;
        let (black, luma, chroma) = if full_range {
            (0, 1., 1.)
        } else {
            (16, 255. / 219., 255. / 224.)
        };
        let fixed = |value: f64| (value * 65536.).round() as i32;
        Self {
            black,
            luma: fixed(luma),
            red_v: fixed(2. * (1. - red) * chroma),
            green_u: fixed(2. * blue * (1. - blue) / green * chroma),
            green_v: fixed(2. * red * (1. - red) / green * chroma),
            blue_u: fixed(2. * (1. - blue) * chroma),
        }
    }

    pub(crate) fn bgra(&self, y: u8, u: u8, v: u8) -> [u8; 4] {
        let y = (i32::from(y) - self.black) * self.luma + 32768;
        let (u, v) = (i32::from(u) - 128, i32::from(v) - 128);
        let byte = |value: i32| (value >> 16).clamp(0, 255) as u8;
        [
            byte(y + self.blue_u * u),
            byte(y - self.green_u * u - self.green_v * v),
            byte(y + self.red_v * v),
            255,
        ]
    }
}

/// The sample at `at` of a row, in 8 bits.
fn sample(row: &[u8], at: usize, depth: u8) -> u8 {
    if depth > 8 {
        let value = u16::from_ne_bytes([row[2 * at], row[2 * at + 1]]);
        (value >> (depth - 8)).min(255) as u8
    } else {
        row[at]
    }
}

pub(crate) fn to_bgra(picture: &Picture) -> Option<Vec<u8>> {
    let (width, height) = (picture.width(), picture.height());
    let depth = picture.bit_depth();
    let (matrix, full_range) = picture.colour();
    let colour = Colour::new(matrix, full_range, height);
    let chroma = picture.plane_size(1);
    let mut out = Vec::with_capacity(width * height * 4);
    for row in 0..height {
        let luma = picture.row(0, row)?;
        let planes = match chroma {
            Some((chroma_width, chroma_height)) => {
                let at = row / height.div_ceil(chroma_height);
                let halved = width.div_ceil(chroma_width);
                Some((picture.row(1, at)?, picture.row(2, at)?, halved))
            },
            None => None,
        };
        for column in 0..width {
            let y = sample(luma, column, depth);
            let (u, v) = planes.map_or((128, 128), |(u, v, halved)| {
                (
                    sample(u, column / halved, depth),
                    sample(v, column / halved, depth),
                )
            });
            // Matrix 0: the planes are green, blue and red.
            out.extend_from_slice(&if matrix == 0 {
                [u, y, v, 255]
            } else {
                colour.bgra(y, u, v)
            });
        }
    }
    Some(out)
}

fn time_of(picture: &Picture) -> f64 {
    picture.timestamp() as f64 / MICROSECONDS
}

fn run(shared: &Shared, renderer: &Mutex<dyn VideoFrameRenderer>) -> Result<(), String> {
    let mut decoder = Decoder::new().map_err(|error| error.to_string())?;
    let mut decoded = Vec::new();
    let mut ready: VecDeque<Picture> = VecDeque::new();
    // The times of the packets that the decoder has and has given no picture of. It gives a
    // picture some packets later.
    let mut in_work: VecDeque<f64> = VecDeque::new();
    let mut generation = 0;
    // The decoder has given its last pictures.
    let mut drained = false;
    let mut broken = 0;
    // When a picture was last shown, or none was wanted.
    let mut shown_at = Instant::now();
    #[cfg(test)]
    let mut hooks = shared.lock().video.hooks;
    loop {
        let hidden = renderer
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_hidden();
        let (packet, now, coming, at_end, seeking, playing, off) = {
            let mut state = shared.lock();
            if state.closed {
                return Ok(());
            }
            let now = shared.clock.now();
            state.video.prune(now);
            let off = hidden || state.video.off;
            if state.video.generation != generation {
                generation = state.video.generation;
                decoder.reset();
                ready.clear();
                in_work.clear();
                drained = false;
            }
            let full = ready.len() >= AHEAD;
            let packet = if off || full {
                None
            } else {
                state.video.take_next()
            };
            // The reader may wait for one of these.
            if packet.is_some() || state.video.full != full || state.video.hidden != hidden {
                state.video.full = full;
                state.video.hidden = hidden;
                shared.changed.notify_all();
            }
            (
                packet,
                now,
                state.video.next_time(),
                state.end.is_some(),
                state.seeking,
                state.playing,
                off,
            )
        };

        let mut busy = packet.is_some();
        if let Some(packet) = packet {
            #[cfg(test)]
            thread::sleep(hooks.decode_delay);
            in_work.push_back(packet.time);
            let timestamp = (packet.time * MICROSECONDS).round() as i64;
            match decoder.decode(&packet.data, timestamp, &mut decoded) {
                Ok(()) => broken = 0,
                Err(error) => {
                    broken += 1;
                    if broken > BROKEN_PACKETS {
                        return Err(error.to_string());
                    }
                },
            }
            drained = false;
        } else if at_end && !off && !drained && coming.is_none() && ready.len() < AHEAD {
            let finished = decoder.finish(&mut decoded);
            #[cfg(test)]
            let finished = if std::mem::take(&mut hooks.fail_drain) {
                // EINVAL
                Err(servo_media_av1::Error(-22))
            } else {
                finished
            };
            // A picture that is broken is passed over, as before the end.
            match finished {
                Ok(()) => drained = true,
                Err(error) => {
                    broken += 1;
                    if broken > BROKEN_PACKETS {
                        log::warn!("The last pictures are not decoded: {error}");
                        drained = true;
                    }
                },
            }
            if drained {
                in_work.clear();
            }
            busy = true;
        }
        for picture in decoded.drain(..) {
            // Half a microsecond: the decoder is told the time in whole ones.
            while in_work
                .front()
                .is_some_and(|time| *time <= time_of(&picture) + 0.5 / MICROSECONDS)
            {
                in_work.pop_front();
            }
            ready.push_back(picture);
        }

        if !playing || seeking {
            shown_at = Instant::now();
        }
        let overdue = shown_at.elapsed() >= LATE;

        // A picture whose successor is due too is late, and is not shown.
        while !overdue && ready.len() >= 2 && time_of(&ready[1]) <= now {
            ready.pop_front();
            busy = true;
        }
        // The first picture of a file may begin a little after 0.
        let due = ready
            .front()
            .is_some_and(|picture| time_of(picture) <= now.max(0.05));
        // The one after it may be due too, and still be in the decoder or before it.
        let successor = ready
            .get(1)
            .map(time_of)
            .or_else(|| in_work.front().copied())
            .or(coming);
        if due &&
            !off &&
            !seeking &&
            (overdue || successor.is_none_or(|time| time > now.max(0.05))) &&
            let Some(picture) = ready.pop_front()
        {
            show(shared, renderer, &picture)?;
            shown_at = Instant::now();
            busy = true;
        }

        if !busy {
            let wait = if playing && !off { 5 } else { 50 };
            let state = shared.lock();
            if !state.closed {
                drop(
                    shared
                        .changed
                        .wait_timeout(state, Duration::from_millis(wait)),
                );
            }
        }
    }
}

fn show(
    shared: &Shared,
    renderer: &Mutex<dyn VideoFrameRenderer>,
    picture: &Picture,
) -> Result<(), String> {
    let frame = to_bgra(picture)
        .and_then(|bytes| {
            VideoFrame::new(
                picture.width() as i32,
                picture.height() as i32,
                Arc::new(Bgra(Arc::new(bytes))),
            )
        })
        .ok_or("a picture cannot be shown")?;
    renderer
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .render(frame);
    shared.send(PlayerEvent::VideoFrameUpdated);
    Ok(())
}

/// Starts the thread of the pictures. It ends when the player is closed.
pub fn spawn(
    shared: Arc<Shared>,
    renderer: Arc<Mutex<dyn VideoFrameRenderer>>,
) -> Result<(), String> {
    thread::Builder::new()
        .name("MediaPictures".to_owned())
        .spawn(
            move || match pixels::catch_decoder_panic(|| run(&shared, &*renderer)) {
                Some(Ok(())) => {},
                Some(Err(why)) => shared.fail(why),
                None => shared.fail("the video decoder panicked".to_owned()),
            },
        )
        .map(drop)
        .map_err(|_| "no thread for the pictures".to_owned())
}

#[cfg(test)]
mod tests {
    use super::{Colour, VideoQueue};

    #[test]
    fn colours_of_the_limited_and_the_full_range() {
        let limited = Colour::new(6, false, 64);
        assert_eq!(limited.bgra(16, 128, 128), [0, 0, 0, 255]);
        assert_eq!(limited.bgra(235, 128, 128), [255, 255, 255, 255]);
        // Red in BT.601.
        assert_eq!(limited.bgra(81, 90, 240), [0, 0, 254, 255]);
        // Red in BT.709, which a file without a matrix is taken for from 720 rows on.
        assert_eq!(
            Colour::new(2, false, 720).bgra(63, 102, 240),
            [0, 1, 255, 255]
        );
        assert_eq!(Colour::new(1, true, 64).bgra(255, 128, 128), [255; 4]);
    }

    #[test]
    fn the_queue_keeps_what_is_from_the_last_key_frame_before_the_clock() {
        let mut queue = VideoQueue::default();
        // Nothing can be decoded before a key frame.
        queue.push(0., false, &[0], 0.);
        assert_eq!(queue.held(), 0);
        for number in 0..10 {
            queue.push(f64::from(number), number % 4 == 0, &[0; 2], 0.);
        }
        assert_eq!(queue.held(), 20);
        queue.prune(5.);
        assert_eq!(queue.held(), 12);
        assert_eq!(queue.take_next().map(|packet| packet.time), Some(4.));
    }

    #[test]
    fn what_the_decoder_has_had_does_not_count() {
        let mut queue = VideoQueue::default();
        let packet = vec![0; 1024 * 1024];
        // One group of pictures of 100 MiB, which the decoder keeps up with.
        for number in 0..100 {
            queue.push(f64::from(number), number == 0, &packet, 0.);
            assert!(queue.take_next().is_some(), "{number}");
        }
        assert_eq!((queue.held(), queue.generation), (0, 0));
    }
}
