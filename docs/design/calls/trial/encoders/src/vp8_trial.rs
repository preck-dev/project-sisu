/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! `vp8-trial <stream.ivf> [pictures.yuv]`: the VP8 decoder in Rust reads a stream three times, as
//! fast as it can on one thread. It prints the time for one picture, and writes the pictures of
//! the first time, for a comparison with another decoder.

use std::fs::File;
use std::io::{BufWriter, Write};
use std::time::Instant;

use vp8_decoder::Decoder;
use vp8_decoder::ivf::IvfReader;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let stream = std::fs::read(&args[0]).unwrap();
    println!("vp8-decoder reads {}", args[0].rsplit('/').next().unwrap());
    for round in 1..=3 {
        let mut file = args
            .get(1)
            .filter(|_| round == 1)
            .map(|path| BufWriter::new(File::create(path).unwrap()));
        let mut decoder = Decoder::new();
        let mut times = Vec::new();
        let mut shown = 0;
        for frame in IvfReader::new(&stream).unwrap() {
            let data = frame.unwrap().data;
            let start = Instant::now();
            let picture = decoder.decode(data).unwrap();
            times.push(start.elapsed().as_secs_f64() * 1e3);
            if let Some(picture) = picture {
                shown += 1;
                if let Some(file) = &mut file {
                    file.write_all(&picture.to_i420()).unwrap();
                }
            }
        }
        if let Some(mut file) = file {
            file.flush().unwrap();
        }
        let (width, height) = decoder.dimensions().unwrap();
        let mean = times.iter().sum::<f64>() / times.len() as f64;
        times.sort_by(f64::total_cmp);
        println!(
            "round {round}: {shown} pictures of {width} x {height}; for one: mean {mean:.2} ms, 95 % within {:.2} ms, longest {:.2} ms; at 30 a second {:.1} % of a core",
            times[(times.len() - 1) * 95 / 100],
            times[times.len() - 1],
            mean * 3.0,
        );
    }
}
