// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The trial of video decoders (issue #2698). One decoder for each build.
//!
//! `video-trial FILE full`: decode as fast as possible.
//! `video-trial FILE paced FPS`: one picture each 1/FPS s, as a player would ask, with
//! 200 ms decoded ahead; a picture that is ready after its time counts as late.
//! `video-trial FILE hash N`: a checksum of the first N pictures (8 bit only).
//!
//! FILE is IVF for the decoders in Rust and MP4 for Media Foundation (`mf`).
//! With `mf`, the mode may be followed by `d3d` to give Media Foundation a D3D11 device.

mod decoders;
#[cfg(feature = "mf")]
mod mf;
mod usage;

use std::time::{Duration, Instant};

/// How far ahead of its time a picture may be decoded.
const AHEAD: Duration = Duration::from_millis(200);

/// A decoder that cannot keep up is stopped after this long; the figures are of what it did.
const LONGEST: Duration = Duration::from_secs(90);

/// Receives each decoded picture, in the order of display.
pub struct Sink {
    start: Instant,
    /// The time between two pictures, when paced.
    interval: Option<Duration>,
    /// How many pictures to add to the checksum.
    to_hash: u64,
    hash: u64,
    pictures: u64,
    late: u64,
    worst_late: Duration,
    size: (usize, usize),
}

impl Sink {
    fn new(interval: Option<Duration>, to_hash: u64) -> Sink {
        Sink {
            start: Instant::now(),
            interval,
            to_hash,
            hash: 0xcbf2_9ce4_8422_2325,
            pictures: 0,
            late: 0,
            worst_late: Duration::ZERO,
            size: (0, 0),
        }
    }

    pub fn wants_hash(&self) -> bool {
        self.pictures < self.to_hash
    }

    /// Adds the visible bytes of one row of a plane to the checksum (FNV-1a).
    pub fn hash_row(&mut self, row: &[u8]) {
        for byte in row {
            self.hash = (self.hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3);
        }
    }

    /// `true` when the decoder has been given enough and should be left alone.
    pub fn done(&self) -> bool {
        (self.to_hash > 0 && self.pictures >= self.to_hash) || self.start.elapsed() >= LONGEST
    }

    /// A picture is ready.
    pub fn picture(&mut self, width: usize, height: usize) {
        self.size = (width, height);
        if let Some(interval) = self.interval {
            let due = self.start + AHEAD + interval * self.pictures as u32;
            let now = Instant::now();
            if now > due {
                self.late += 1;
                self.worst_late = self.worst_late.max(now - due);
            } else if due - now > AHEAD {
                std::thread::sleep(due - now - AHEAD);
            }
        }
        self.pictures += 1;
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let usage = "video-trial FILE full|paced FPS|hash N [d3d]";
    let file = args.get(1).expect(usage);
    let mode = args.get(2).map(String::as_str).expect(usage);
    let number = || -> u64 { args.get(3).and_then(|n| n.parse().ok()).expect(usage) };
    let (interval, to_hash) = match mode {
        "full" => (None, 0),
        "paced" => (Some(Duration::from_secs(1) / number() as u32), 0),
        "hash" => (None, number()),
        _ => panic!("{usage}"),
    };
    let d3d = args.last().is_some_and(|arg| arg == "d3d");

    let input = decoders::Input::read(file);
    let memory_before = usage::memory();
    let cpu_before = usage::cpu_seconds();
    let mut sink = Sink::new(interval, to_hash);
    let result = decoders::decode(&input, d3d, &mut sink);
    let wall = sink.start.elapsed().as_secs_f64();
    let cpu = usage::cpu_seconds() - cpu_before;
    let memory = usage::memory();

    if let Err(error) = result {
        println!(
            "{{\"error\": {:?}, \"pictures\": {}}}",
            error, sink.pictures
        );
        std::process::exit(1);
    }
    let pictures = sink.pictures.max(1) as f64;
    println!(
        "{{\"pictures\": {}, \"width\": {}, \"height\": {}, \"wall_s\": {:.3}, \"fps\": {:.1}, \
         \"cpu_s\": {:.3}, \"cpu_ms_per_picture\": {:.3}, \"cores_busy\": {:.2}, \"late\": {}, \
         \"worst_late_ms\": {:.1}, \"peak_private_mb\": {:.1}, \"peak_working_set_mb\": {:.1}, \
         \"input_private_mb\": {:.1}, \"hash\": \"{:016x}\"}}",
        sink.pictures,
        sink.size.0,
        sink.size.1,
        wall,
        pictures / wall,
        cpu,
        cpu * 1000.0 / pictures,
        cpu / wall,
        sink.late,
        sink.worst_late.as_secs_f64() * 1000.0,
        memory.peak_private,
        memory.peak_working_set,
        memory_before.peak_private,
        sink.hash,
    );
}
