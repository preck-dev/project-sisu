/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! `judge <folder> <seconds>`: what one side sent against what the other got.

use std::collections::HashMap;
use std::path::Path;

use trial_common::{FRAME, sound};

fn log(path: &Path) -> Vec<(String, i128)> {
    std::fs::read_to_string(path)
        .unwrap()
        .lines()
        .map(|line| {
            let (hash, time) = line.split_once(' ').unwrap();
            (hash.to_owned(), time.parse().unwrap())
        })
        .collect()
}

/// How alike two sounds are, from 0 to 1, whatever their loudness.
fn alike(a: &[f32], b: &[f32]) -> f64 {
    let (mut ab, mut aa, mut bb) = (0f64, 0f64, 0f64);
    for (x, y) in a.iter().zip(b) {
        let (x, y) = (f64::from(*x), f64::from(*y));
        ab += x * y;
        aa += x * x;
        bb += y * y;
    }
    ab / (aa * bb).sqrt().max(f64::MIN_POSITIVE)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let folder = Path::new(&args[0]);
    let frames = args[1].parse::<usize>().unwrap() * 50;
    for (from, to, seed) in [("offer", "answer", 7), ("answer", "offer", 1_000_003)] {
        let sent = log(&folder.join(format!("{from}.sent")));
        let received = log(&folder.join(format!("{to}.received")));
        let order: HashMap<&str, usize> = sent
            .iter()
            .enumerate()
            .map(|(i, (hash, _))| (hash.as_str(), i))
            .collect();
        assert_eq!(order.len(), sent.len(), "two frames are the same");
        let places: Vec<usize> = received
            .iter()
            .map(|(hash, _)| *order.get(hash.as_str()).expect("a changed frame"))
            .collect();
        assert!(places.is_sorted(), "frames out of order");
        let mut way: Vec<i128> = places
            .iter()
            .zip(&received)
            .map(|(i, (_, at))| at - sent[*i].1)
            .collect();
        way.sort_unstable();
        let at = |part: f64| way[((way.len() - 1) as f64 * part) as usize] as f64 / 1e3;

        let heard: Vec<f32> = std::fs::read(folder.join(format!("{to}.f32")))
            .unwrap()
            .chunks_exact(4)
            .map(|bytes| f32::from_le_bytes(bytes.try_into().unwrap()))
            .collect();
        let original = &sound(seed, frames)[places[0] * FRAME..];
        // The encoder's and the decoder's own delay.
        let (best, delay) = (0..FRAME)
            .map(|delay| (alike(original, &heard[delay..]), delay))
            .max_by(|a, b| a.0.total_cmp(&b.0))
            .unwrap();
        println!(
            "{from} to {to}: {} of {} frames, in order and unchanged; first one is number {}; way through both libraries: \
             median {:.2} ms, 95 % {:.2} ms, longest {:.2} ms; sound alike {best:.4} at {delay} samples",
            received.len(),
            sent.len(),
            places[0],
            at(0.5),
            at(0.95),
            at(1.0),
        );
    }
}
