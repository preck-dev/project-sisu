/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Pictures and sounds that say what they are. Each source has a number. A picture shows that
//! number, its own number and a check in 32 black or white fields of its upper half; the lower half
//! is noise, so that there is something to send. A sound is a tone whose pitch is the source's
//! number. `page.html` does the same on its side.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::time::{Duration, Instant};

use opus_pure::{Application, OpusDecoder, OpusEncoder};
use trial_common::{FRAME, RATE, Random};
use vp8_decoder::Decoder;
use vp8_encoder::{Encoder, EncoderConfig, Picture};

const COLUMNS: usize = 8;
const ROWS: usize = 4;
/// Columns and rows of the noise.
const NOISE: (usize, usize) = (20, 6);

fn check(source: u32, number: u32) -> u32 {
    (source * 31 + (number & 0xFF) * 7 + (number >> 8) * 13 + 0x5A) & 0xFF
}

fn code(source: u32, number: u32) -> u32 {
    let number = number & 0xFFFF;
    source << 24 | number << 8 | check(source, number)
}

/// The source and the number of a picture, or nothing if the fields do not fit together.
fn read(picture: &vp8_decoder::Picture<'_>) -> Option<(u32, u32)> {
    let (width, height) = (picture.width as usize, picture.height as usize);
    let mut bits = 0u32;
    for row in 0..ROWS {
        for column in 0..COLUMNS {
            let x = (2 * column + 1) * width / (2 * COLUMNS);
            let y = (2 * row + 1) * height / (4 * ROWS);
            let mut sum = 0usize;
            for line in y - 1..=y + 1 {
                for place in x - 1..=x + 1 {
                    sum += usize::from(picture.y[line * picture.y_stride + place]);
                }
            }
            bits = bits << 1 | u32::from(sum / 9 > 127);
        }
    }
    let (source, number) = (bits >> 24, bits >> 8 & 0xFFFF);
    (bits & 0xFF == check(source, number)).then_some((source, number))
}

/// What this side films: one source in one or several sizes.
pub struct Camera {
    pub source: u32,
    sizes: Vec<(usize, usize, Encoder)>,
    number: u32,
    random: Random,
    noise: Vec<u8>,
}

impl Camera {
    pub fn new(source: u32, sizes: &[(usize, usize, u32)]) -> Self {
        let sizes = sizes
            .iter()
            .map(|&(width, height, rate)| {
                let config = EncoderConfig::new(width as u32, height as u32, 30, rate);
                (width, height, Encoder::new(config).unwrap())
            })
            .collect();
        Self {
            source,
            sizes,
            number: 0,
            random: Random(u64::from(source) + 99),
            noise: vec![128; NOISE.0 * NOISE.1],
        }
    }

    pub fn request_key(&mut self, size: usize) {
        self.sizes[size].2.request_keyframe();
    }

    pub fn request_all_keys(&mut self) {
        for (_, _, encoder) in &mut self.sizes {
            encoder.request_keyframe();
        }
    }

    /// The next picture in each size, and its time at 90 kHz.
    pub fn film(&mut self) -> (u32, Vec<(usize, Vec<u8>)>) {
        let bits = code(self.source, self.number);
        let time = self.number.wrapping_mul(3_000);
        self.number += 1;
        // Half of the noise is new in each picture.
        let half = NOISE.0 * NOISE.1 / 2;
        let from = self.number as usize % 2 * half;
        for field in &mut self.noise[from..from + half] {
            *field = 60 + (self.random.next() % 130) as u8;
        }
        let mut out = Vec::new();
        for (size, (width, height, encoder)) in self.sizes.iter_mut().enumerate() {
            let (width, height) = (*width, *height);
            let mut i420 = vec![128u8; width * height * 3 / 2];
            for y in 0..height {
                for x in 0..width {
                    i420[y * width + x] = if y < height / 2 {
                        let field = (2 * y * ROWS / height) * COLUMNS + x * COLUMNS / width;
                        if bits >> (31 - field) & 1 == 1 {
                            215
                        } else {
                            40
                        }
                    } else {
                        let row = (2 * y - height) * NOISE.1 / height;
                        self.noise[row * NOISE.0 + x * NOISE.0 / width]
                    };
                }
            }
            let picture = Picture::from_i420(&i420, width as u32, height as u32).unwrap();
            if let Some(frame) = encoder.encode(&picture, false).unwrap() {
                out.push((size, frame.data));
            }
        }
        (time, out)
    }
}

pub fn pitch(source: u32) -> f32 {
    300.0 + 100.0 * source as f32
}

/// What this side says: one tone.
pub struct Microphone {
    pub source: u32,
    encoder: OpusEncoder,
    frame: u32,
}

impl Microphone {
    pub fn new(source: u32) -> Self {
        let mut encoder = OpusEncoder::new(RATE as i32, 1, Application::Voip).unwrap();
        encoder.bitrate_bps = 32_000;
        Self {
            source,
            encoder,
            frame: 0,
        }
    }

    pub fn speak(&mut self) -> (u32, Vec<u8>) {
        let time = self.frame.wrapping_mul(FRAME as u32);
        let mut block = [0f32; FRAME];
        for (i, sample) in block.iter_mut().enumerate() {
            let at = (u64::from(time) + i as u64) as f64 / RATE as f64;
            let turn = std::f64::consts::TAU * f64::from(pitch(self.source)) * at;
            *sample = 0.3 * turn.sin() as f32;
        }
        let mut packet = [0u8; 1_500];
        let length = self.encoder.encode(&block, FRAME, &mut packet).unwrap();
        self.frame += 1;
        (time, packet[..length].to_vec())
    }
}

/// The number of the source whose tone is the loudest of all, if there is a clear one.
fn hear(samples: &[f32]) -> Option<u32> {
    let energy: f32 = samples.iter().map(|sample| sample * sample).sum();
    if energy / (samples.len() as f32) < 1e-4 {
        return None;
    }
    let strength = |source: u32| {
        let step = std::f32::consts::TAU * pitch(source) / RATE as f32;
        let (mut re, mut im) = (0f32, 0f32);
        for (i, sample) in samples.iter().enumerate() {
            re += sample * (step * i as f32).cos();
            im += sample * (step * i as f32).sin();
        }
        // 1 for a pure tone of this pitch.
        2.0 * (re * re + im * im) / (samples.len() as f32 * energy)
    };
    (1..=20)
        .map(|source| (source, strength(source)))
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .filter(|(_, strength)| *strength > 0.5)
        .map(|(source, _)| source)
}

/// What came of one source since the last question, and the longest time without anything new.
#[derive(Default)]
struct Seen {
    count: u32,
    last: Option<Instant>,
    gap: Duration,
    size: (u32, u32),
    newest: Option<u32>,
}

impl Seen {
    fn note(&mut self, begin: Instant, now: Instant) {
        self.count += 1;
        self.gap = self.gap.max(now - self.last.unwrap_or(begin));
        self.last = Some(now);
    }
}

struct Ear {
    decoder: OpusDecoder,
    samples: Vec<f32>,
    newest: Option<u32>,
    source: Option<u32>,
}

struct Eye {
    decoder: Decoder,
    /// A picture is missing: nothing is shown until the next key picture.
    broken: bool,
    asked: Option<Instant>,
}

/// Everything that arrives at this side.
pub struct Audience {
    begin: Instant,
    ears: BTreeMap<String, Ear>,
    eyes: BTreeMap<String, Eye>,
    pictures: BTreeMap<(u32, String), (Seen, String)>,
    sounds: BTreeMap<u32, Seen>,
    /// Pictures whose fields do not fit together, and packets that a decoder refused.
    pub wrong: u32,
    pub keys_asked: u32,
}

impl Audience {
    pub fn new() -> Self {
        Self {
            begin: Instant::now(),
            ears: BTreeMap::new(),
            eyes: BTreeMap::new(),
            pictures: BTreeMap::new(),
            sounds: BTreeMap::new(),
            wrong: 0,
            keys_asked: 0,
        }
    }

    pub fn sound(&mut self, from: &str, time: u32, opus: &[u8]) {
        let now = Instant::now();
        let ear = self.ears.entry(from.to_owned()).or_insert_with(|| Ear {
            decoder: OpusDecoder::new(RATE as i32, 1).unwrap(),
            samples: Vec::new(),
            newest: None,
            source: None,
        });
        // Each frame that arrives counts; only those in order are listened to.
        if ear
            .newest
            .is_none_or(|newest| time.wrapping_sub(newest) as i32 > 0)
        {
            ear.newest = Some(time);
            let mut block = [0f32; FRAME];
            if ear.decoder.decode(opus, FRAME, &mut block).is_err() {
                self.wrong += 1;
                return;
            }
            ear.samples.extend_from_slice(&block);
            if ear.samples.len() >= 5 * FRAME {
                ear.source = hear(&ear.samples);
                ear.samples.clear();
            }
        }
        if let Some(source) = ear.source {
            self.sounds.entry(source).or_default().note(self.begin, now);
        }
    }

    /// One whole coded picture. `after_gap`: the one before it is missing. Says whether a key
    /// picture has to be asked for.
    pub fn picture(
        &mut self,
        from: &str,
        layer: &str,
        stream: &str,
        data: &[u8],
        after_gap: bool,
    ) -> bool {
        let now = Instant::now();
        let eye = self.eyes.entry(from.to_owned()).or_insert_with(|| Eye {
            decoder: Decoder::new(),
            broken: true,
            asked: None,
        });
        // The lowest bit of a coded picture of VP8 is 0 for a key picture.
        let key = data.first().is_some_and(|first| first & 1 == 0);
        eye.broken = !key && (eye.broken || after_gap);
        if !eye.broken {
            match eye.decoder.decode(data) {
                Ok(Some(picture)) => match read(&picture) {
                    Some((source, number)) => {
                        let size = (picture.width, picture.height);
                        let place = (source, layer.to_owned());
                        let (seen, known) = self.pictures.entry(place).or_default();
                        if seen.newest != Some(number) {
                            seen.newest = Some(number);
                            seen.size = size;
                            seen.note(self.begin, now);
                            stream.clone_into(known);
                        }
                    },
                    None => self.wrong += 1,
                },
                Ok(None) => {},
                Err(_) => {
                    self.wrong += 1;
                    eye.broken = true;
                },
            }
        }
        let ask = eye.broken &&
            eye.asked
                .is_none_or(|asked| now - asked > Duration::from_millis(300));
        if ask {
            eye.asked = Some(now);
            self.keys_asked += 1;
        }
        ask
    }

    /// One line for each source, and begins anew:
    /// `v <source> <pictures> <longest pause in ms> <size> <layer> <stream>` or
    /// `s <source> <frames> <longest pause in ms>`.
    pub fn report(&mut self) -> String {
        let now = Instant::now();
        let mut out = String::new();
        for ((source, layer), (seen, stream)) in &self.pictures {
            let gap = seen.gap.max(now - seen.last.unwrap_or(self.begin));
            writeln!(
                out,
                "v {source} {} {} {}x{} {} {}",
                seen.count,
                gap.as_millis(),
                seen.size.0,
                seen.size.1,
                if layer.is_empty() { "-" } else { layer },
                if stream.is_empty() { "-" } else { stream },
            )
            .unwrap();
        }
        for (source, seen) in &self.sounds {
            let gap = seen.gap.max(now - seen.last.unwrap_or(self.begin));
            writeln!(out, "s {source} {} {}", seen.count, gap.as_millis()).unwrap();
        }
        self.pictures.clear();
        self.sounds.clear();
        self.begin = now;
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_says_what_it_is_in_each_size() {
        let mut camera = Camera::new(14, &[(640, 360, 4_000_000), (160, 90, 2_000_000)]);
        let mut audience = Audience::new();
        for _ in 0..30 {
            for (size, data) in camera.film().1 {
                audience.picture(&size.to_string(), &size.to_string(), "x", &data, false);
            }
        }
        let report = audience.report();
        assert!(report.contains("v 14 30 "), "{report}");
        assert!(report.contains("640x360 0 x"), "{report}");
        assert!(report.contains("160x90 1 x"), "{report}");
        assert_eq!(audience.wrong, 0);
    }

    #[test]
    fn a_lost_picture_stops_the_show_until_a_key_picture() {
        let mut camera = Camera::new(3, &[(320, 180, 3_000_000)]);
        let mut audience = Audience::new();
        for i in 0..20 {
            let data = camera.film().1.remove(0).1;
            assert_eq!(audience.picture("a", "", "", &data, i == 10), i == 10);
        }
        assert!(audience.report().contains("v 3 10 "));
        camera.request_key(0);
        let data = camera.film().1.remove(0).1;
        assert!(!audience.picture("a", "", "", &data, true));
        assert!(audience.report().contains("v 3 1 "));
    }

    #[test]
    fn a_tone_is_told_from_its_neighbours() {
        for source in 1..=20 {
            let mut microphone = Microphone::new(source);
            let mut audience = Audience::new();
            for _ in 0..50 {
                let (time, opus) = microphone.speak();
                audience.sound("a", time, &opus);
            }
            let report = audience.report();
            assert!(report.starts_with(&format!("s {source} ")), "{report}");
            assert_eq!(report.lines().count(), 1, "{report}");
        }
    }
}
