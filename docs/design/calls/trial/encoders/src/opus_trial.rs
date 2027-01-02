/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! `opus-trial <speech.wav>`: the Opus encoders in Rust, and libopus beside them with the feature
//! `reference`: processor time for 20 ms of speech, bytes, and how close the sound stays. All
//! packets are decoded by the same decoder (opus-pure).

use std::time::Instant;

const RATE: usize = 48_000;
const FRAME: usize = 960;
const BITRATE: i32 = 32_000;

type Encode = Box<dyn FnMut(&[f32], &mut [u8]) -> usize>;

/// A WAV file with one channel of 16-bit samples at 16 kHz, brought to 48 kHz by straight lines
/// between the samples.
fn read(path: &str) -> Vec<f32> {
    let bytes = std::fs::read(path).unwrap();
    assert_eq!(u16::from_le_bytes([bytes[22], bytes[23]]), 1, "one channel");
    assert_eq!(
        u32::from_le_bytes(bytes[24..28].try_into().unwrap()),
        16_000,
        "16 kHz"
    );
    let data = bytes.windows(4).position(|four| four == b"data").unwrap() + 8;
    let samples: Vec<f32> = bytes[data..]
        .chunks_exact(2)
        .map(|two| f32::from(i16::from_le_bytes([two[0], two[1]])) / 32_768.0)
        .collect();
    let mut out = Vec::new();
    for pair in samples.windows(2) {
        for third in 0..3 {
            out.push(pair[0] + (pair[1] - pair[0]) * third as f32 / 3.0);
        }
    }
    out.truncate(out.len() / FRAME * FRAME);
    out
}

/// The mean over the frames with sound in them, each held between -10 and 35 dB.
fn closeness(original: &[f32], decoded: &[f32]) -> (f64, usize) {
    (0..FRAME)
        .step_by(4)
        .map(|delay| {
            let (mut sum, mut count) = (0f64, 0);
            for (a, b) in original
                .chunks_exact(FRAME)
                .zip(decoded[delay..].chunks_exact(FRAME))
            {
                let power: f64 = a.iter().map(|x| f64::from(x * x)).sum();
                let error: f64 = a
                    .iter()
                    .zip(b)
                    .map(|(x, y)| f64::from((x - y) * (x - y)))
                    .sum();
                if power / FRAME as f64 > 1e-5 {
                    sum += (10.0 * (power / error.max(1e-12)).log10()).clamp(-10.0, 35.0);
                    count += 1;
                }
            }
            (sum / f64::from(count), delay)
        })
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .unwrap()
}

fn encoders(complexity: i32) -> Vec<(&'static str, Encode)> {
    let mut list: Vec<(&'static str, Encode)> = Vec::new();
    #[cfg(feature = "reference")]
    {
        let mut encoder =
            opus::Encoder::new(RATE as u32, opus::Channels::Mono, opus::Application::Voip).unwrap();
        encoder.set_bitrate(opus::Bitrate::Bits(BITRATE)).unwrap();
        encoder.set_complexity(complexity).unwrap();
        list.push((
            "libopus (C)",
            Box::new(move |pcm, out| encoder.encode_float(pcm, out).unwrap()),
        ));
    }
    {
        let mut encoder =
            opus_pure::OpusEncoder::new(RATE as i32, 1, opus_pure::Application::Voip).unwrap();
        encoder.bitrate_bps = BITRATE;
        encoder.complexity = complexity;
        list.push((
            "opus-pure",
            Box::new(move |pcm, out| encoder.encode(pcm, FRAME, out).unwrap()),
        ));
    }
    {
        let mut encoder =
            rusty_opus::OpusEncoder::new(RATE as i32, 1, rusty_opus::Application::Voip).unwrap();
        encoder.bitrate_bps = BITRATE;
        encoder.complexity = complexity;
        list.push((
            "rusty-opus",
            Box::new(move |pcm, out| encoder.encode(pcm, FRAME, out).unwrap()),
        ));
    }
    {
        let mut encoder =
            opus_rs::OpusEncoder::new(RATE as i32, 1, opus_rs::Application::Voip).unwrap();
        encoder.bitrate_bps = BITRATE;
        encoder.complexity = complexity;
        list.push((
            "opus-rs",
            Box::new(move |pcm, out| encoder.encode(pcm, FRAME, out).unwrap()),
        ));
    }
    {
        let mut encoder =
            ropus::Encoder::builder(RATE as u32, ropus::Channels::Mono, ropus::Application::Voip)
                .bitrate(ropus::Bitrate::Bits(BITRATE as u32))
                .complexity(complexity as u8)
                .build()
                .unwrap();
        list.push((
            "ropus",
            Box::new(move |pcm, out| encoder.encode_float(pcm, out).unwrap()),
        ));
    }
    list
}

fn main() {
    let speech = read(&std::env::args().nth(1).expect("<speech.wav>"));
    let repeats = 20;
    println!(
        "{} frames of 20 ms, {repeats} times, {BITRATE} bits a second, one channel, 48 kHz",
        speech.len() / FRAME
    );
    println!(
        "| Encoder | Complexity | Encoding 20 ms, mean | The slowest 1 % | Bits a second | Closeness | Decoding 20 ms |"
    );
    println!("| --- | --- | --- | --- | --- | --- | --- |");
    for complexity in [5, 10] {
        for (name, mut encode) in encoders(complexity) {
            let mut times = Vec::new();
            let mut packets = Vec::new();
            for _ in 0..repeats {
                for block in speech.chunks_exact(FRAME) {
                    let mut packet = [0u8; 1_500];
                    let start = Instant::now();
                    let length = encode(block, &mut packet);
                    times.push(start.elapsed().as_secs_f64() * 1e6);
                    packets.push(packet[..length].to_vec());
                }
            }
            let mut decoder = opus_pure::OpusDecoder::new(RATE as i32, 1).unwrap();
            let mut decoded = Vec::new();
            let start = Instant::now();
            for packet in &packets {
                let mut block = [0f32; FRAME];
                decoder.decode(packet, FRAME, &mut block).unwrap();
                decoded.extend_from_slice(&block);
            }
            let decoding = start.elapsed().as_secs_f64() * 1e6 / packets.len() as f64;
            let bytes: usize = packets.iter().map(Vec::len).sum();
            let original: Vec<f32> = speech
                .iter()
                .copied()
                .cycle()
                .take(speech.len() * repeats)
                .collect();
            let (close, delay) = closeness(&original, &decoded);
            let mean = times.iter().sum::<f64>() / times.len() as f64;
            times.sort_by(f64::total_cmp);
            println!(
                "| {name} | {complexity} | {mean:.0} µs | {:.0} µs | {:.0} | {close:.2} dB at {delay} samples | {decoding:.0} µs |",
                times[times.len() * 99 / 100],
                bytes as f64 * 8.0 * 50.0 / packets.len() as f64,
            );
        }
    }
}
