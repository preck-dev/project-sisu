// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The trial's program. `run.sh` calls it.
//!
//! * `zstd-trial check FILE..`: every decoder gives back every file, whatever the level and the pieces.
//! * `zstd-trial speed FILE..`: MB of output a second, the best of the runs of two seconds.
//! * `zstd-trial frames FILE..`: the C library and mzstd on frames that differ in one thing each.
//! * `zstd-trial memory`: the most that a decoder takes from Rust's allocator for a frame of a few bytes.
//! * `zstd-trial damage SECONDS SEED FILE..`: damaged frames, compared with the C library.
//! * `zstd-trial why SECONDS SEED FILE..`: why a candidate refuses damaged frames that the C library takes.
//! * `zstd-trial seeds DIRECTORY FILE..`: small frames for the fuzzer to begin with.

use std::alloc::{GlobalAlloc, Layout, System};
use std::collections::BTreeMap;
use std::io::Write;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use zstd_trial::{CANDIDATES, Decoder, Outcome, Verdict, WINDOW_LOG, compare, decode};

/// Counts what is taken from Rust's allocator. The C library uses `malloc`, so it is not counted.
struct Counting;

static NOW: AtomicUsize = AtomicUsize::new(0);
static MOST: AtomicUsize = AtomicUsize::new(0);

// SAFETY: every call is handed on to the system's allocator unchanged.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let now = NOW.fetch_add(layout.size(), Ordering::Relaxed) + layout.size();
        MOST.fetch_max(now, Ordering::Relaxed);
        // SAFETY: as the caller promised.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        NOW.fetch_sub(layout.size(), Ordering::Relaxed);
        // SAFETY: as the caller promised.
        unsafe { System.dealloc(pointer, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let (command, rest) = arguments.split_first().expect("a command");
    match command.as_str() {
        "check" => check(&read(rest)),
        "speed" => speed(&read(rest)),
        "memory" => memory(),
        "frames" => frames(&read(rest)),
        "damage" => damage(
            rest[0].parse().expect("seconds"),
            rest[1].parse().expect("a seed"),
            &read(&rest[2..]),
        ),
        "why" => why(
            rest[0].parse().expect("seconds"),
            rest[1].parse().expect("a seed"),
            &read(&rest[2..]),
        ),
        "seeds" => {
            for (number, frame) in small_frames(&read(&rest[1..])).iter().enumerate() {
                let path = Path::new(&rest[0]).join(format!("{number}.zst"));
                std::fs::write(path, frame).expect("a seed is written");
            }
        },
        _ => panic!("no such command: {command}"),
    }
}

fn read(paths: &[String]) -> Vec<(String, Vec<u8>)> {
    paths
        .iter()
        .map(|path| {
            let name = Path::new(path).file_name().expect("a file");
            let data = std::fs::read(path).unwrap_or_else(|error| panic!("{path}: {error}"));
            (name.to_string_lossy().into_owned(), data)
        })
        .collect()
}

/// A frame as a server sends it: the window is at most 8 MiB, and there may be a checksum.
fn compress(data: &[u8], level: i32, checksum: bool) -> Vec<u8> {
    let mut encoder = zstd::stream::write::Encoder::new(Vec::new(), level).expect("an encoder");
    encoder.include_checksum(checksum).expect("a checksum");
    if level > 19 {
        encoder.window_log(WINDOW_LOG.into()).expect("a window");
    }
    encoder.write_all(data).expect("compressed");
    encoder.finish().expect("a frame")
}

fn check(files: &[(String, Vec<u8>)]) {
    let mut failures = 0;
    let mut done = 0;
    for (name, data) in files {
        for level in [-5, 1, 3, 11, 19, 22] {
            let frame = compress(data, level, level % 2 != 0);
            for decoder in [Decoder::C].into_iter().chain(CANDIDATES) {
                for piece in [1, 7, 1400, 8192, usize::MAX / 2] {
                    if piece < 1400 && level != 3 {
                        continue;
                    }
                    done += 1;
                    let outcome = decode(decoder, &frame, piece, usize::MAX);
                    if !matches!(&outcome, Outcome::Frame(output, _) if output == data) {
                        failures += 1;
                        let what = match outcome {
                            Outcome::Refused(error) => error,
                            _ => "other output".to_owned(),
                        };
                        println!("WRONG {decoder:?} {name} level {level} piece {piece}: {what}");
                    }
                }
            }
        }
    }
    println!("check: {done} frames decoded, {failures} wrong");
}

fn speed(files: &[(String, Vec<u8>)]) {
    println!("| File | Level | Size | Packed | C | mzstd | zrip | ruzstd | structured-zstd |");
    println!("| --- | --- | --- | --- | --- | --- | --- | --- | --- |");
    for (name, data) in files {
        for level in [3, 19] {
            let frame = compress(data, level, false);
            print!("| {name} | {level} | {} | {} |", data.len(), frame.len());
            for decoder in [Decoder::C].into_iter().chain(CANDIDATES) {
                let mut best = Duration::MAX;
                let start = Instant::now();
                while start.elapsed() < Duration::from_secs(2) {
                    let begin = Instant::now();
                    std::hint::black_box(decode(decoder, &frame, 8192, usize::MAX));
                    best = best.min(begin.elapsed());
                }
                print!(" {:.0} |", data.len() as f64 / 1e6 / best.as_secs_f64());
            }
            println!();
        }
    }
}

/// The C library and mzstd on frames that differ in one thing each.
fn frames(files: &[(String, Vec<u8>)]) {
    println!("| File | Level | Size named | Checksum | Window log | Piece | Packed | C | mzstd |");
    for (name, data) in files {
        for (level, log) in [
            (3, 0),
            (3, 17),
            (3, 20),
            (3, 23),
            (1, 0),
            (4, 0),
            (5, 0),
            (19, 0),
        ] {
            for (sized, checksum) in [(false, false), (true, false), (false, true), (true, true)] {
                let mut encoder =
                    zstd::stream::write::Encoder::new(Vec::new(), level).expect("an encoder");
                encoder.include_checksum(checksum).expect("a checksum");
                if log > 0 {
                    encoder.window_log(log).expect("a window");
                }
                if sized {
                    encoder
                        .set_pledged_src_size(Some(data.len() as u64))
                        .expect("a size");
                }
                encoder.write_all(data).expect("compressed");
                let frame = encoder.finish().expect("a frame");
                for piece in [8192, usize::MAX / 2] {
                    print!(
                        "| {name} | {level} | {sized} | {checksum} | {log} | {} | {} |",
                        piece.min(frame.len()),
                        frame.len()
                    );
                    for decoder in [Decoder::C, Decoder::Mzstd] {
                        let mut best = Duration::MAX;
                        let start = Instant::now();
                        while start.elapsed() < Duration::from_secs(1) {
                            let begin = Instant::now();
                            let outcome = decode(decoder, &frame, piece, usize::MAX);
                            best = best.min(begin.elapsed());
                            assert!(matches!(&outcome, Outcome::Frame(o, _) if o == data));
                        }
                        print!(" {:.0} |", data.len() as f64 / 1e6 / best.as_secs_f64());
                    }
                    println!();
                }
            }
        }
    }
}

/// A frame of ten bytes that names a window and holds one block, 128 KiB of the same byte.
fn memory() {
    println!("| Window | Decoder | Answer | Most memory (KiB) |");
    println!("| --- | --- | --- | --- |");
    for log in [20, WINDOW_LOG, WINDOW_LOG + 1, 27, 31] {
        // The magic number, a descriptor that gives no size, and the window.
        let mut frame = vec![0x28, 0xb5, 0x2f, 0xfd, 0, (log - 10) << 3];
        // The header of the last block: its size, its kind (repeated) and that it is the last.
        let block: u32 = ((128 << 10) << 3) | (1 << 1) | 1;
        frame.extend_from_slice(&block.to_le_bytes()[..3]);
        frame.push(b'a');
        for decoder in CANDIDATES {
            let before = NOW.load(Ordering::Relaxed);
            MOST.store(before, Ordering::Relaxed);
            let outcome = decode(decoder, &frame, 8192, usize::MAX);
            let most = (MOST.load(Ordering::Relaxed) - before) >> 10;
            let answer = match outcome {
                Outcome::Frame(output, _) => format!("{} bytes", output.len()),
                Outcome::Refused(_) => "refused".to_owned(),
                Outcome::TooMuch => "too much".to_owned(),
            };
            println!("| 2^{log} | {decoder:?} | {answer} | {most} |");
        }
    }
}

/// Frames of up to some KiB, written at several levels.
fn small_frames(files: &[(String, Vec<u8>)]) -> Vec<Vec<u8>> {
    let mut frames = Vec::new();
    for (index, (_, data)) in files.iter().enumerate() {
        for (step, level) in [-5, 1, 3, 11, 19].into_iter().enumerate() {
            for length in [40, 900, 6000, 40_000] {
                let last = data.len().saturating_sub(length).max(1);
                let start = (index * 7919 + step * 104_729) % last;
                let part = &data[start..data.len().min(start + length)];
                frames.push(compress(part, level, step % 2 == 0));
            }
        }
    }
    // One byte many times, and a frame of several blocks.
    frames.push(compress(&[b'a'; 300_000], 3, true));
    let first = &files[0].1;
    frames.push(compress(&first[..first.len().min(400_000)], 3, true));
    frames
}

/// xorshift64*: the same damage for the same seed.
struct Random(u64);

impl Random {
    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 33) as usize % limit.max(1)
    }
}

fn damaged(random: &mut Random, frames: &[Vec<u8>]) -> Vec<u8> {
    let mut frame = frames[random.below(frames.len())].clone();
    for _ in 0..=random.below(4) {
        let length = frame.len();
        // Half of the damage falls on the headers, where it does the most.
        let place = if random.below(2) == 0 {
            random.below(length.min(40))
        } else {
            random.below(length)
        };
        match random.below(6) {
            0 | 1 => frame[place] ^= 1 << random.below(8),
            2 => frame[place] = random.below(256) as u8,
            3 => frame.truncate(place.max(5)),
            4 => {
                let other = &frames[random.below(frames.len())];
                let from = random.below(other.len());
                frame.truncate(place.max(4));
                frame.extend_from_slice(&other[from..]);
            },
            _ => {
                let end = length.min(place + 1 + random.below(8));
                frame.drain(place..end);
                if frame.is_empty() {
                    frame.push(0);
                }
            },
        }
    }
    frame
}

fn why(seconds: u64, seed: u64, files: &[(String, Vec<u8>)]) {
    const MOST: usize = 16 << 20;
    let frames = small_frames(files);
    let mut random = Random(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    let mut reasons: BTreeMap<(String, String), u64> = BTreeMap::new();
    let mut inputs = 0_u64;
    let mut taken_by_c = 0_u64;
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(seconds) {
        let frame = damaged(&mut random, &frames);
        inputs += 1;
        let Outcome::Frame(expected, taken) = decode(Decoder::C, &frame, 8192, MOST) else {
            continue;
        };
        taken_by_c += 1;
        for candidate in CANDIDATES {
            let reason = match decode(candidate, &frame[..taken], 8192, MOST) {
                Outcome::Frame(output, _) if output == expected => continue,
                Outcome::Refused(error) => error,
                _ => "OTHER OUTPUT".to_owned(),
            };
            *reasons
                .entry((format!("{candidate:?}"), reason))
                .or_default() += 1;
        }
    }
    println!("why: {inputs} inputs, seed {seed}; the C library takes {taken_by_c}");
    for ((candidate, reason), count) in reasons {
        println!("{candidate}: {count}: {reason}");
    }
}

fn damage(seconds: u64, seed: u64, files: &[(String, Vec<u8>)]) {
    let frames = small_frames(files);
    let mut random = Random(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    // For each decoder and kind of difference: how many inputs, and the shortest of them.
    let mut finds: BTreeMap<(String, String), (u64, Vec<u8>)> = BTreeMap::new();
    let mut slowest = [Duration::ZERO; CANDIDATES.len()];
    let mut inputs = 0_u64;
    let start = Instant::now();
    std::panic::set_hook(Box::new(|_| {}));
    while start.elapsed() < Duration::from_secs(seconds) {
        let frame = damaged(&mut random, &frames);
        let piece = [3, 700, 8192][random.below(3)];
        inputs += 1;
        for (candidate, slowest) in CANDIDATES.into_iter().zip(&mut slowest) {
            let begin = Instant::now();
            let verdict = catch_unwind(AssertUnwindSafe(|| compare(candidate, &frame, piece)));
            *slowest = begin.elapsed().max(*slowest);
            let verdict = match verdict {
                Ok(Verdict::Same) => continue,
                Ok(verdict) => format!("{verdict:?}"),
                Err(_) => "PANIC".to_owned(),
            };
            let find = finds
                .entry((format!("{candidate:?}"), verdict))
                .or_insert_with(|| (0, frame.clone()));
            find.0 += 1;
            if frame.len() < find.1.len() {
                find.1 = frame.clone();
            }
        }
    }
    println!("damage: {inputs} inputs, seed {seed}; slowest answers {slowest:?}");
    for ((candidate, verdict), (count, shortest)) in finds {
        let hex: String = shortest
            .iter()
            .take(200)
            .map(|byte| format!("{byte:02x}"))
            .collect();
        println!(
            "{candidate} {verdict}: {count}; the shortest has {} bytes: {hex}",
            shortest.len()
        );
    }
}
