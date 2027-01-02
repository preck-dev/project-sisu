// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Decoding one sound track into the one format that is played.

use std::sync::OnceLock;

use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{Fft, FixedSync, Indexing, Resampler};
use symphonia::core::codecs::CodecParameters;
use symphonia::core::codecs::audio::well_known::CODEC_ID_OPUS;
use symphonia::core::codecs::audio::{AudioCodecParameters, AudioDecoder, AudioDecoderOptions};
use symphonia::core::codecs::registry::CodecRegistry;
use symphonia::core::common::Tier;
use symphonia::core::formats::Track;
use symphonia::core::packet::Packet;
use symphonia_opus::OpusDecoder;

/// Frames a second of what is played.
pub const RATE: u32 = 48_000;
/// Channels of what is played, one after another in each frame.
pub const CHANNELS: usize = 2;

const MIN_RATE: u32 = 3_000;
const MAX_RATE: u32 = 192_000;
const MAX_CHANNELS: usize = 8;
/// Frames that the resampler takes at once.
const CHUNK: usize = 1024;

fn codecs() -> &'static CodecRegistry {
    static CODECS: OnceLock<CodecRegistry> = OnceLock::new();
    CODECS.get_or_init(|| {
        let mut codecs = CodecRegistry::new();
        symphonia::default::register_enabled_codecs(&mut codecs);
        codecs.register_audio_decoder_at_tier::<OpusDecoder>(Tier::Fallback);
        codecs
    })
}

fn check_format(rate: u32, channels: usize) -> Result<(), String> {
    if !(MIN_RATE..=MAX_RATE).contains(&rate) {
        return Err(format!("a sample rate of {rate} is not played"));
    }
    if channels == 0 || channels > MAX_CHANNELS {
        return Err(format!("{channels} channels are not played"));
    }
    Ok(())
}

/// A decoder of one track, whose output is stereo at [`RATE`].
pub struct SoundDecoder {
    decoder: Box<dyn AudioDecoder>,
    resampler: Option<Resample>,
    /// The sample rate that the resampler was made for.
    rate: u32,
    decoded: Vec<f32>,
}

impl SoundDecoder {
    pub fn new(track: &Track) -> Result<Self, String> {
        let Some(CodecParameters::Audio(parameters)) = &track.codec_params else {
            return Err("the track has no sound".to_owned());
        };
        // What the container says is checked before a decoder is made of it. What it does not
        // say is checked on what is decoded.
        check_format(
            parameters.sample_rate.unwrap_or(RATE),
            parameters
                .channels
                .as_ref()
                .map_or(1, |channels| channels.count()),
        )?;
        Self::from_parameters(parameters)
    }

    /// A decoder of Opus packets that come without their container. `head` is the `OpusHead`
    /// of RFC 7845.
    pub fn opus(head: &[u8]) -> Result<Self, String> {
        // The longest has a channel table of 255 entries.
        if !(19..=21 + 255).contains(&head.len()) || !head.starts_with(b"OpusHead") {
            return Err("not an OpusHead".to_owned());
        }
        check_format(RATE, usize::from(head[9]))?;
        let mut parameters = AudioCodecParameters::new();
        parameters
            .for_codec(CODEC_ID_OPUS)
            .with_extra_data(head.into());
        Self::from_parameters(&parameters)
    }

    fn from_parameters(parameters: &AudioCodecParameters) -> Result<Self, String> {
        let decoder = codecs()
            .make_audio_decoder(parameters, &AudioDecoderOptions::default())
            .map_err(|error| error.to_string())?;
        Ok(Self {
            decoder,
            resampler: None,
            rate: RATE,
            decoded: Vec::new(),
        })
    }

    /// Appends what `packet` holds to `out`. A packet that is broken adds nothing and is `false`.
    pub fn decode(&mut self, packet: &Packet, out: &mut Vec<f32>) -> Result<bool, String> {
        let buffer = match self.decoder.decode(packet) {
            Ok(buffer) => buffer,
            Err(symphonia::core::errors::Error::DecodeError(_)) => return Ok(false),
            Err(error) => return Err(error.to_string()),
        };
        if buffer.frames() == 0 {
            return Ok(true);
        }
        let rate = buffer.spec().rate();
        let channels = buffer.spec().channels().count();
        check_format(rate, channels)?;
        self.decoded.clear();
        buffer.copy_to_vec_interleaved(&mut self.decoded);
        let stereo = to_stereo(&self.decoded, channels);
        if rate != self.rate {
            self.finish(out)?;
            self.resampler = (rate != RATE).then(|| Resample::new(rate)).transpose()?;
            self.rate = rate;
        }
        match &mut self.resampler {
            Some(resampler) => resampler.push(&stereo, out)?,
            None => out.extend_from_slice(&stereo),
        }
        Ok(true)
    }

    /// Appends what is still inside, at the end of the track.
    pub fn finish(&mut self, out: &mut Vec<f32>) -> Result<(), String> {
        if let Some(resampler) = &mut self.resampler {
            resampler.finish(out)?;
        }
        Ok(())
    }

    /// Forgets everything, before a packet that does not follow the last one.
    pub fn reset(&mut self) {
        self.decoder.reset();
        self.resampler = None;
        self.rate = RATE;
    }
}

/// Mixes interleaved frames of `channels` channels to two. The layouts of four and six channels
/// are the usual ones (left, right, centre, low, back left, back right); of others the first
/// two are played.
fn to_stereo(frames: &[f32], channels: usize) -> Vec<f32> {
    const HALF_POWER: f32 = std::f32::consts::FRAC_1_SQRT_2;
    match channels {
        1 => frames
            .iter()
            .flat_map(|sample| [*sample, *sample])
            .collect(),
        2 => frames.to_vec(),
        _ => frames
            .chunks_exact(channels)
            .flat_map(|frame| {
                let (mut left, mut right) = (frame[0], frame[1]);
                if channels == 4 {
                    left += HALF_POWER * frame[2];
                    right += HALF_POWER * frame[3];
                } else if channels == 6 {
                    left += HALF_POWER * (frame[2] + frame[4]);
                    right += HALF_POWER * (frame[2] + frame[5]);
                }
                [left.clamp(-1., 1.), right.clamp(-1., 1.)]
            })
            .collect(),
    }
}

struct Resample {
    resampler: Fft<f32>,
    waiting: Vec<f32>,
    /// Frames of the resampler's delay that are still to be dropped.
    skip: usize,
    /// Frames taken in and given out, to end at the right length.
    taken: u64,
    given: u64,
    rate: u32,
}

impl Resample {
    fn new(rate: u32) -> Result<Self, String> {
        let resampler = Fft::<f32>::new(
            rate as usize,
            RATE as usize,
            CHUNK,
            CHANNELS,
            FixedSync::Input,
        )
        .map_err(|error| error.to_string())?;
        let skip = resampler.output_delay();
        Ok(Self {
            resampler,
            waiting: Vec::new(),
            skip,
            taken: 0,
            given: 0,
            rate,
        })
    }

    fn push(&mut self, frames: &[f32], out: &mut Vec<f32>) -> Result<(), String> {
        self.taken += (frames.len() / CHANNELS) as u64;
        self.waiting.extend_from_slice(frames);
        while self.waiting.len() / CHANNELS >= self.resampler.input_frames_next() {
            let used = self.resampler.input_frames_next();
            self.process(used, None, out)?;
            self.waiting.drain(..used * CHANNELS);
        }
        Ok(())
    }

    fn process(
        &mut self,
        frames: usize,
        partial: Option<usize>,
        out: &mut Vec<f32>,
    ) -> Result<(), String> {
        let input = InterleavedSlice::new(&self.waiting[..frames * CHANNELS], CHANNELS, frames)
            .map_err(|error| error.to_string())?;
        let indexing = partial.map(|length| Indexing {
            input_offset: 0,
            output_offset: 0,
            partial_len: Some(length),
            active_channels_mask: None,
        });
        let output = self
            .resampler
            .process(&input, indexing.as_ref())
            .map_err(|error| error.to_string())?
            .take_data();
        let skipped = self.skip.min(output.len() / CHANNELS);
        self.skip -= skipped;
        self.given += (output.len() / CHANNELS - skipped) as u64;
        out.extend_from_slice(&output[skipped * CHANNELS..]);
        Ok(())
    }

    fn finish(&mut self, out: &mut Vec<f32>) -> Result<(), String> {
        let expected = (self.taken * u64::from(RATE)).div_ceil(u64::from(self.rate));
        // The rest of the input, and then silence until the delay has come out.
        let mut partial = self.waiting.len() / CHANNELS;
        while self.given < expected {
            let frames = self.resampler.input_frames_next();
            self.waiting.resize(frames * CHANNELS, 0.);
            self.process(frames, Some(partial), out)?;
            self.waiting.clear();
            partial = 0;
        }
        let over = (self.given - expected) as usize;
        out.truncate(out.len().saturating_sub(over * CHANNELS));
        self.given = expected;
        self.waiting.clear();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channels_are_mixed_to_two() {
        assert_eq!(to_stereo(&[0.5, -0.5], 1), [0.5, 0.5, -0.5, -0.5]);
        assert_eq!(to_stereo(&[0.1, 0.2, 0.9], 3), [0.1, 0.2]);
        let mixed = to_stereo(&[0., 0., 0.5, 1., 0., 0.], 6);
        assert!((mixed[0] - 0.353_553).abs() < 1e-4 && mixed[0] == mixed[1]);
    }

    #[test]
    fn resampling_keeps_the_length_and_the_level() {
        for rate in [3_000, 8_000, 44_100, 96_000, 192_000] {
            let mut resample = Resample::new(rate).unwrap();
            let mut out = Vec::new();
            resample
                .push(&vec![0.5; rate as usize * CHANNELS], &mut out)
                .unwrap();
            resample.finish(&mut out).unwrap();
            assert_eq!(out.len(), RATE as usize * CHANNELS, "{rate}");
            assert!((out[RATE as usize] - 0.5).abs() < 0.01, "{rate}");
        }
    }

    #[test]
    fn rates_and_channels_have_limits() {
        assert!(check_format(2_999, 2).is_err());
        assert!(check_format(192_001, 2).is_err());
        assert!(check_format(48_000, 0).is_err());
        assert!(check_format(48_000, 9).is_err());
        assert!(check_format(3_000, 8).is_ok());
        assert!(check_format(192_000, 1).is_ok());
    }
}
