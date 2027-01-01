/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! `video-trial <clip.y4m or clip.h264> <folder> [encoder]`: one encoder after the other gets the
//! pictures of the clip at 30 a second, as a camera gives them. It prints the processor time of
//! the whole process, the delay from handing a picture in to having its bytes, and the size, and
//! writes the streams into the folder.

use std::fmt::Write as _;
use std::time::{Duration, Instant};

use rusty_h264_common::YuvFrame;

const FPS: u32 = 30;
const BITRATE: u32 = 1_500_000;
const PICTURES: usize = 240;

struct Clip {
    width: usize,
    height: usize,
    /// Planar 4:2:0.
    pictures: Vec<Vec<u8>>,
}

/// The pictures that have come out: the number of each and its bytes.
type Out = Vec<(usize, Vec<u8>)>;

trait Encoder {
    fn submit(&mut self, number: usize, picture: &[u8], clip: &Clip);
    fn poll(&mut self, out: &mut Out);
    /// The end of the stream: everything that is still held back.
    fn finish(&mut self, _out: &mut Out) {}
}

fn read(path: &str) -> Clip {
    if path.ends_with(".h264") {
        let stream = std::fs::read(path).unwrap();
        let frames = rusty_h264_decoder::Decoder::new()
            .decode_stream(&stream)
            .unwrap();
        let (width, height) = (frames[0].width, frames[0].height);
        let pictures = frames
            .iter()
            .take(PICTURES)
            .map(|frame| [&frame.y[..], &frame.u, &frame.v].concat())
            .collect();
        return Clip {
            width,
            height,
            pictures,
        };
    }
    use std::io::{BufRead, BufReader, Read};
    let mut file = BufReader::new(std::fs::File::open(path).unwrap());
    let mut header = String::new();
    file.read_line(&mut header).unwrap();
    let field = |letter: char| {
        header
            .split_whitespace()
            .find_map(|word| word.strip_prefix(letter))
            .unwrap()
    };
    let (width, height) = (field('W').parse().unwrap(), field('H').parse().unwrap());
    let (rate, per) = field('F').split_once(':').unwrap();
    let rate = rate.parse::<f64>().unwrap() / per.parse::<f64>().unwrap();
    let step = (rate / f64::from(FPS)).round() as usize;
    let mut pictures = Vec::new();
    for number in 0.. {
        let mut line = Vec::new();
        if pictures.len() == PICTURES || file.read_until(b'\n', &mut line).unwrap() == 0 {
            break;
        }
        let mut picture = vec![0; width * height * 3 / 2];
        if file.read_exact(&mut picture).is_err() {
            break;
        }
        if number % step == 0 {
            pictures.push(picture);
        }
    }
    Clip {
        width,
        height,
        pictures,
    }
}

#[cfg(unix)]
fn cpu() -> Duration {
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `time` is valid for the call.
    unsafe { libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID, &mut time) };
    Duration::new(time.tv_sec as u64, time.tv_nsec as u32)
}

/// By the cycles of the process's threads. `GetProcessTimes` looks only at each tick of the clock,
/// and missed up to half of the work that is done in short pieces between two sleeps.
#[cfg(windows)]
fn cpu() -> Duration {
    use std::sync::OnceLock;

    use windows::Win32::System::Threading::GetCurrentProcess;
    use windows::Win32::System::WindowsProgramming::QueryProcessCycleTime;
    fn cycles() -> u64 {
        let mut cycles = 0;
        // SAFETY: `cycles` is valid for the call.
        unsafe { QueryProcessCycleTime(GetCurrentProcess(), &mut cycles) }.unwrap();
        cycles
    }
    // How many there are in a second of work: the most of five tries, as another program can only
    // take some away.
    static RATE: OnceLock<f64> = OnceLock::new();
    let rate = *RATE.get_or_init(|| {
        let one = || {
            let (start, before) = (Instant::now(), cycles());
            while start.elapsed() < Duration::from_millis(100) {
                std::hint::spin_loop();
            }
            (cycles() - before) as f64 / start.elapsed().as_secs_f64()
        };
        (0..5).map(|_| one()).fold(0.0, f64::max)
    });
    Duration::from_secs_f64(cycles() as f64 / rate)
}

fn ivf(four: &[u8; 4], clip: &Clip, packets: &Out) -> Vec<u8> {
    let mut file = b"DKIF\0\0\x20\0".to_vec();
    file.extend_from_slice(four);
    file.extend_from_slice(&(clip.width as u16).to_le_bytes());
    file.extend_from_slice(&(clip.height as u16).to_le_bytes());
    file.extend_from_slice(&FPS.to_le_bytes());
    file.extend_from_slice(&1u32.to_le_bytes());
    file.extend_from_slice(&(packets.len() as u32).to_le_bytes());
    file.extend_from_slice(&[0; 4]);
    for (number, data) in packets {
        file.extend_from_slice(&(data.len() as u32).to_le_bytes());
        file.extend_from_slice(&(*number as u64).to_le_bytes());
        file.extend_from_slice(data);
    }
    file
}

/// The brightness of an H.264 stream against the clip, over all pictures.
fn likeness(stream: &[u8], clip: &Clip) -> String {
    let frames = match rusty_h264_decoder::Decoder::new().decode_stream(stream) {
        Ok(frames) if frames.len() == clip.pictures.len() => frames,
        Ok(frames) => return format!("{} pictures decoded", frames.len()),
        Err(error) => return format!("not decoded: {error:?}"),
    };
    let size = clip.width * clip.height;
    let mut error = 0u64;
    for (frame, picture) in frames.iter().zip(&clip.pictures) {
        error += frame
            .y
            .iter()
            .zip(&picture[..size])
            .map(|(a, b)| u64::from(a.abs_diff(*b)).pow(2))
            .sum::<u64>();
    }
    let mean = error as f64 / (size * frames.len()) as f64;
    format!("{:.2} dB", 10.0 * (255.0 * 255.0 / mean).log10())
}

fn trial(name: &str, kind: &str, clip: &Clip, folder: &str, encoder: &mut dyn Encoder) {
    let gap = Duration::from_secs(1) / FPS;
    let mut submitted = Vec::new();
    let mut delays = Vec::new();
    let mut packets = Out::new();
    let before = cpu();
    let begin = Instant::now();
    let mut note = |submitted: &[Instant], packets: &Out, had: usize| {
        let now = Instant::now();
        delays.extend(
            packets[had..]
                .iter()
                .map(|(number, _)| (now - submitted[*number]).as_secs_f64() * 1e3),
        );
    };
    for (number, picture) in clip.pictures.iter().enumerate() {
        let due = begin + gap * number as u32;
        while Instant::now() < due {
            if packets.len() < submitted.len() {
                let had = packets.len();
                encoder.poll(&mut packets);
                note(&submitted, &packets, had);
                std::thread::sleep(
                    Duration::from_micros(500).min(due.saturating_duration_since(Instant::now())),
                );
            } else {
                std::thread::sleep(due.saturating_duration_since(Instant::now()));
            }
        }
        submitted.push(Instant::now());
        let had = packets.len();
        encoder.submit(number, picture, clip);
        encoder.poll(&mut packets);
        note(&submitted, &packets, had);
    }
    let late = packets.len();
    encoder.finish(&mut packets);
    let wall = begin.elapsed().as_secs_f64();
    let used = (cpu() - before).as_secs_f64();
    let seconds = clip.pictures.len() as f64 / f64::from(FPS);
    let bytes: usize = packets.iter().map(|(_, data)| data.len()).sum();
    let stream: Vec<u8> = packets
        .iter()
        .flat_map(|(_, data)| data.iter().copied())
        .collect();
    let (extension, file) = match kind {
        "H264" => ("h264", stream.clone()),
        "AV1" => ("av1.ivf", ivf(b"AV01", clip, &packets)),
        _ => ("vp8.ivf", ivf(b"VP80", clip, &packets)),
    };
    let file_name: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    std::fs::write(format!("{folder}/{file_name}.{extension}"), file).unwrap();
    delays.sort_by(f64::total_cmp);
    let at = |part: f64| {
        delays
            .get(((delays.len() as f64 - 1.0) * part) as usize)
            .copied()
            .unwrap_or(f64::NAN)
    };
    let mut line = String::new();
    write!(
        line,
        "| {name} | {:.0} % of a core | {:.1} ms | {:.1} ms, 95 %: {:.1} ms, longest {:.1} ms | {:.2} Mbit/s | {} of {} ({} only at the end) | {:.1} s for {seconds:.0} s |",
        used / seconds * 100.0,
        used * 1e3 / clip.pictures.len() as f64,
        at(0.5),
        at(0.95),
        at(1.0),
        bytes as f64 * 8.0 / seconds / 1e6,
        packets.len(),
        clip.pictures.len(),
        packets.len() - late,
        wall,
    )
    .unwrap();
    if kind == "H264" {
        write!(line, " {} |", likeness(&stream, clip)).unwrap();
    }
    println!("{line}");
}

/// A stream that came out of an encoder that gives one picture for one picture.
struct Direct<F>(F, Out);

impl<F: FnMut(usize, &[u8], &Clip) -> Option<Vec<u8>>> Encoder for Direct<F> {
    fn submit(&mut self, number: usize, picture: &[u8], clip: &Clip) {
        if let Some(data) = (self.0)(number, picture, clip) {
            self.1.push((number, data));
        }
    }
    fn poll(&mut self, out: &mut Out) {
        out.append(&mut self.1);
    }
}

fn vp8(clip: &Clip) -> Box<dyn Encoder> {
    let config =
        vp8_encoder::EncoderConfig::new(clip.width as u32, clip.height as u32, FPS, BITRATE);
    let mut encoder = vp8_encoder::Encoder::new(config).unwrap();
    Box::new(Direct(
        move |_, picture: &[u8], clip: &Clip| {
            let picture =
                vp8_encoder::Picture::from_i420(picture, clip.width as u32, clip.height as u32)
                    .unwrap();
            encoder
                .encode(&picture, false)
                .unwrap()
                .map(|frame| frame.data)
        },
        Out::new(),
    ))
}

fn h264_rust(clip: &Clip) -> Box<dyn Encoder> {
    use rusty_h264_encoder::{Encoder as Rusty, EncoderConfig, Preset};
    let mut config = EncoderConfig::baseline(clip.width, clip.height);
    config.preset = Preset::Fast;
    config.gop_size = 3_000;
    config.scenecut = 0;
    config.lookahead = 0;
    config.mbtree = false;
    config.bframes = 0;
    config.bitrate = BITRATE;
    config.framerate = FPS as f32;
    let mut encoder = Rusty::new(config).unwrap();
    Box::new(Direct(
        move |_, picture: &[u8], clip: &Clip| {
            let (y, rest) = picture.split_at(clip.width * clip.height);
            let (u, v) = rest.split_at(rest.len() / 2);
            let frame = YuvFrame {
                width: clip.width,
                height: clip.height,
                y: y.to_vec(),
                u: u.to_vec(),
                v: v.to_vec(),
            };
            Some(encoder.encode(&frame)).filter(|data| !data.is_empty())
        },
        Out::new(),
    ))
}

#[cfg(unix)]
macro_rules! av1 {
    ($module:ident, $library:ident) => {
        mod $module {
            use $library::prelude::*;

            use super::{BITRATE, Clip, FPS, Out};

            pub struct Av1(Context<u8>);

            impl Av1 {
                pub fn new(clip: &Clip, threads: usize) -> Self {
                    let mut config = EncoderConfig::with_speed_preset(10);
                    config.width = clip.width;
                    config.height = clip.height;
                    config.time_base = Rational::new(1, u64::from(FPS));
                    config.low_latency = true;
                    config.bitrate = BITRATE as i32;
                    config.quantizer = 255;
                    config.min_key_frame_interval = 0;
                    config.max_key_frame_interval = 3_000;
                    config.tiles = threads;
                    config.speed_settings.rdo_lookahead_frames = 1;
                    config.speed_settings.scene_detection_mode = SceneDetectionSpeed::None;
                    Self(
                        Config::new()
                            .with_encoder_config(config)
                            .with_threads(threads)
                            .new_context()
                            .unwrap(),
                    )
                }
            }

            impl super::Encoder for Av1 {
                fn submit(&mut self, _: usize, picture: &[u8], clip: &Clip) {
                    let mut frame = self.0.new_frame();
                    let (y, rest) = picture.split_at(clip.width * clip.height);
                    let (u, v) = rest.split_at(rest.len() / 2);
                    frame.planes[0].copy_from_raw_u8(y, clip.width, 1);
                    frame.planes[1].copy_from_raw_u8(u, clip.width / 2, 1);
                    frame.planes[2].copy_from_raw_u8(v, clip.width / 2, 1);
                    self.0.send_frame(frame).unwrap();
                }
                fn poll(&mut self, out: &mut Out) {
                    loop {
                        match self.0.receive_packet() {
                            Ok(packet) => out.push((packet.input_frameno as usize, packet.data)),
                            Err(EncoderStatus::Encoded) => {},
                            Err(_) => return,
                        }
                    }
                }
                fn finish(&mut self, out: &mut Out) {
                    self.0.flush();
                    self.poll(out);
                }
            }
        }
    };
}

#[cfg(unix)]
av1!(first, rav1e);
#[cfg(unix)]
av1!(fork, rusty_av1e);

/// Windows' own encoders: Microsoft's in software, and the graphics card's.
#[cfg(windows)]
mod system {
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use kessel_video as kessel;

    use super::{BITRATE, Clip, FPS, Out};

    pub struct System {
        encoder: Box<dyn kessel::VideoEncoder>,
        pub name: String,
    }

    impl System {
        pub fn new(
            clip: &Clip,
            wanted: kessel::ImplPreference,
        ) -> Result<Self, kessel::VideoError> {
            let backend = kessel::system(kessel::SystemConfig::default())?;
            let mut config =
                kessel::EncoderConfig::h264(clip.width as u32, clip.height as u32, FPS, BITRATE);
            config.implementation = wanted;
            let encoder = backend.encoder(config, Arc::new(|| {}))?;
            let info = encoder.info();
            Ok(Self {
                name: format!("Windows {:?}: {}", info.implementation, info.name),
                encoder,
            })
        }
    }

    impl super::Encoder for System {
        fn submit(&mut self, number: usize, picture: &[u8], clip: &Clip) {
            let (y, rest) = picture.split_at(clip.width * clip.height);
            let (u, v) = rest.split_at(rest.len() / 2);
            let mut data = y.to_vec();
            data.extend(u.iter().zip(v).flat_map(|(u, v)| [*u, *v]));
            let (width, height) = (clip.width as u32, clip.height as u32);
            let planes =
                kessel::Planes::tight(kessel::PixelFormat::Nv12, width, height, data).unwrap();
            let at = number as u64 * 1_000_000 / u64::from(FPS);
            let frame = kessel::VideoFrame::from_planes(planes, width, height, at).unwrap();
            if let Err(error) = self
                .encoder
                .submit(&frame, kessel::EncodeOptions::default())
            {
                println!("picture {number} not taken: {error}");
            }
        }
        fn poll(&mut self, out: &mut Out) {
            while let Some(frame) = self.encoder.poll() {
                let frame = frame.unwrap();
                let number = (frame.capture_us * u64::from(FPS)).div_ceil(1_000_000) as usize;
                out.push((number, frame.data.to_vec()));
            }
        }
        fn finish(&mut self, out: &mut Out) {
            let end = Instant::now() + Duration::from_millis(300);
            while Instant::now() < end {
                self.poll(out);
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let clip = read(&args[0]);
    let folder = &args[1];
    let wanted = |name: &str| args.get(2).is_none_or(|only| name.contains(only.as_str()));
    println!(
        "{} pictures of {} x {}, {FPS} a second, {BITRATE} bits a second wanted",
        clip.pictures.len(),
        clip.width,
        clip.height
    );
    println!(
        "| Encoder | Processor | For one picture | Delay: half of them | Size | Pictures | Time | Brightness (H.264 only) |"
    );
    println!("| --- | --- | --- | --- | --- | --- | --- | --- |");
    if wanted("vp8-encoder") {
        trial("vp8-encoder", "VP8", &clip, folder, &mut *vp8(&clip));
    }
    if wanted("rusty_h264") {
        trial("rusty_h264", "H264", &clip, folder, &mut *h264_rust(&clip));
    }
    #[cfg(unix)]
    for threads in [1, 4] {
        let name = format!("rav1e, {threads} threads");
        if wanted(&name) {
            trial(
                &name,
                "AV1",
                &clip,
                folder,
                &mut first::Av1::new(&clip, threads),
            );
        }
        let name = format!("rusty_av1e, {threads} threads");
        if wanted(&name) {
            trial(
                &name,
                "AV1",
                &clip,
                folder,
                &mut fork::Av1::new(&clip, threads),
            );
        }
    }
    #[cfg(windows)]
    for kind in [
        kessel_video::ImplPreference::SoftwareOnly,
        kessel_video::ImplPreference::HardwareOnly,
    ] {
        match system::System::new(&clip, kind) {
            Ok(mut encoder) => {
                let name = encoder.name.clone();
                trial(&name, "H264", &clip, folder, &mut encoder);
            },
            Err(error) => println!("{kind:?}: {error}"),
        }
    }
}
