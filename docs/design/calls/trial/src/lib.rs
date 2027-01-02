/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! What the two sound programs share: the sound, Opus, the socket, the exchange of the two
//! descriptions through files, the loss, and the logs that `judge` reads. Each program brings
//! only a `Peer`, so that they differ in the library and in nothing else.

use std::fmt::Write as _;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::net::{SocketAddr, UdpSocket};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use opus_pure::{Application, OpusDecoder, OpusEncoder};

pub const RATE: usize = 48_000;
/// 20 ms.
pub const FRAME: usize = 960;

/// What a library must do for the trial.
pub trait Peer {
    fn add_address(&mut self, address: SocketAddr);
    fn offer(&mut self) -> String;
    fn answer(&mut self, offer: &str) -> String;
    fn accept(&mut self, answer: &str);
    fn receive(&mut self, from: SocketAddr, to: SocketAddr, datagram: &[u8]);
    fn timeout(&mut self);
    /// Empties the library and says when it wants to be called again.
    fn drain(&mut self, out: &mut Drained) -> Instant;
    fn send(&mut self, rtp_time: u32, opus: &[u8]);
}

#[derive(Default)]
pub struct Drained {
    pub datagrams: Vec<(SocketAddr, Vec<u8>)>,
    pub frames: Vec<(u32, Vec<u8>)>,
    pub connected: bool,
    pub failed: bool,
}

/// One note of 200 ms after the other, each with three partials and a soft start and end, in an
/// order that the seed gives, with a little noise, as from a microphone.
pub fn sound(seed: u64, frames: usize) -> Vec<f32> {
    let note = RATE / 5;
    let mut random = Random(seed);
    let mut out = Vec::with_capacity(frames * FRAME);
    while out.len() < frames * FRAME {
        let pitch = 110.0 * 2f32.powf((random.next() % 24) as f32 / 12.0);
        for i in 0..note {
            let t = i as f32 / RATE as f32;
            let edge = (i.min(note - i) as f32 / 480.0).min(1.0);
            let turn = std::f32::consts::TAU * pitch * t;
            let tone = turn.sin() + 0.5 * (2.0 * turn).sin() + 0.25 * (3.0 * turn).sin();
            let noise = (random.next() % 2_001) as f32 / 1_000.0 - 1.0;
            out.push(edge * 0.25 * tone + 0.002 * noise);
        }
    }
    out.truncate(frames * FRAME);
    out
}

/// xorshift64*: the same losses in each run.
pub struct Random(pub u64);

impl Random {
    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 16
    }
}

pub fn cpu() -> Duration {
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `time` is valid for the call.
    unsafe { libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID, &mut time) };
    Duration::new(time.tv_sec as u64, time.tv_nsec as u32)
}

fn wall() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_micros()
}

fn hash(data: &[u8]) -> u64 {
    let mut hasher = DefaultHasher::new();
    data.hash(&mut hasher);
    hasher.finish()
}

pub struct Options {
    pub offers: bool,
    pub folder: PathBuf,
    pub seconds: usize,
    /// Of 1,000 datagrams that this side sends, so many are thrown away, from the first one on.
    pub loss: u64,
    /// Each round loses other datagrams.
    pub round: u64,
}

impl Options {
    /// `<offer|answer> <folder> <seconds> <loss per 1,000> <round>`
    pub fn read() -> Self {
        let args: Vec<String> = std::env::args().skip(1).collect();
        assert_eq!(
            args.len(),
            5,
            "<offer|answer> <folder> <seconds> <loss per 1,000> <round>"
        );
        Self {
            offers: args[0] == "offer",
            folder: args[1].clone().into(),
            seconds: args[2].parse().unwrap(),
            loss: args[3].parse().unwrap(),
            round: args[4].parse().unwrap(),
        }
    }
    fn name(&self) -> &'static str {
        if self.offers { "offer" } else { "answer" }
    }
    fn seed(&self) -> u64 {
        if self.offers { 7 } else { 1_000_003 }
    }
}

fn put(path: &Path, text: &str) {
    let unfinished = path.with_extension("part");
    std::fs::write(&unfinished, text).unwrap();
    std::fs::rename(unfinished, path).unwrap();
}

fn wait_for(path: &Path) -> String {
    for _ in 0..5_000 {
        if let Ok(text) = std::fs::read_to_string(path) {
            return text;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    panic!("no {}", path.display());
}

pub fn run(peer: &mut dyn Peer, options: &Options) {
    let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    let here = socket.local_addr().unwrap();
    let count = options.seconds * 50;
    let pcm = sound(options.seed(), count);
    let mut encoder = OpusEncoder::new(RATE as i32, 1, Application::Voip).unwrap();
    encoder.bitrate_bps = 32_000;
    let mut decoder = OpusDecoder::new(RATE as i32, 1).unwrap();
    let mut random = Random((options.seed() ^ 0xABCD) + (options.round << 32));
    let mut different = std::collections::HashSet::new();

    peer.add_address(here);
    let (offer, answer) = (
        options.folder.join("offer.sdp"),
        options.folder.join("answer.sdp"),
    );
    if options.offers {
        put(&offer, &peer.offer());
        peer.accept(&wait_for(&answer));
    } else {
        let text = wait_for(&offer);
        put(&answer, &peer.answer(&text));
    }

    let begin = Instant::now();
    let mut connected: Option<(Instant, Duration)> = None;
    let mut codec_time = Duration::ZERO;
    let mut next_frame = 0;
    let mut last_time: Option<u32> = None;
    let (mut sent, mut received, mut decoded) = (String::new(), String::new(), Vec::new());
    let (mut datagrams, mut thrown_away) = (0u64, 0u64);
    let mut buffer = vec![0u8; 2_000];
    // Time for the last frames to arrive.
    let tail = Duration::from_millis(500);

    loop {
        let mut out = Drained::default();
        let wake = peer.drain(&mut out);
        assert!(!out.failed, "the connection failed");
        for (to, datagram) in out.datagrams {
            datagrams += 1;
            if random.next() % 1_000 < options.loss {
                thrown_away += 1;
            } else {
                let _ = socket.send_to(&datagram, to);
            }
        }
        if out.connected && connected.is_none() {
            connected = Some((Instant::now(), cpu()));
        }
        for (time, opus) in out.frames {
            let at = wall();
            let start = cpu();
            let mut block = [0f32; FRAME];
            // A frame that did not come is made up by the decoder.
            let gap = last_time.map_or(0, |last| {
                (time.wrapping_sub(last) / FRAME as u32).saturating_sub(1)
            });
            for _ in 0..gap.min(50) {
                decoder.decode(&[], FRAME, &mut block).unwrap();
                decoded.extend_from_slice(&block);
            }
            let packet = &opus[..opus.len() - 4];
            decoder.decode(packet, FRAME, &mut block).unwrap();
            decoded.extend_from_slice(&block);
            last_time = Some(time);
            codec_time += cpu() - start;
            writeln!(received, "{:016x} {at}", hash(&opus)).unwrap();
        }

        let now = Instant::now();
        let mut deadline = wake;
        if let Some((since, _)) = connected {
            let due = since + Duration::from_millis(20) * next_frame as u32;
            if next_frame < count {
                if now >= due {
                    let start = cpu();
                    let mut packet = [0u8; 1_500];
                    let block = &pcm[next_frame * FRAME..][..FRAME];
                    let length = encoder.encode(block, FRAME, &mut packet).unwrap();
                    codec_time += cpu() - start;
                    different.insert(packet[..length].to_vec());
                    // The number of the frame behind the packet, so that no two are the same. To
                    // both libraries a packet is only bytes.
                    packet[length..length + 4].copy_from_slice(&(next_frame as u32).to_le_bytes());
                    let length = length + 4;
                    writeln!(sent, "{:016x} {}", hash(&packet[..length]), wall()).unwrap();
                    peer.send((next_frame * FRAME) as u32, &packet[..length]);
                    next_frame += 1;
                    continue;
                }
                deadline = deadline.min(due);
            } else if now >= due + tail {
                break;
            } else {
                deadline = deadline.min(due + tail);
            }
        } else {
            assert!(
                begin.elapsed() < Duration::from_secs(30),
                "no connection in 30 s"
            );
        }

        let Some(wait) = deadline
            .checked_duration_since(now)
            .filter(|wait| !wait.is_zero())
        else {
            peer.timeout();
            continue;
        };
        socket
            .set_read_timeout(Some(
                wait.clamp(Duration::from_micros(100), Duration::from_secs(1)),
            ))
            .unwrap();
        match socket.recv_from(&mut buffer) {
            Ok((length, from)) => peer.receive(from, here, &buffer[..length]),
            Err(_) if Instant::now() >= wake => peer.timeout(),
            Err(_) => {},
        }
    }

    let (since, cpu_before) = connected.unwrap();
    let library = cpu() - cpu_before - codec_time;
    let name = options.name();
    let samples: Vec<u8> = decoded
        .iter()
        .flat_map(|sample: &f32| sample.to_le_bytes())
        .collect();
    std::fs::write(options.folder.join(format!("{name}.sent")), sent).unwrap();
    std::fs::write(options.folder.join(format!("{name}.received")), received).unwrap();
    std::fs::write(options.folder.join(format!("{name}.f32")), samples).unwrap();
    let memory = std::fs::read_to_string("/proc/self/status").unwrap();
    let peak = memory
        .lines()
        .find(|line| line.starts_with("VmHWM"))
        .unwrap();
    println!(
        "{name}: connected after {:.1} ms; for {} s of sound each way: library and socket {:.0} ms, Opus {:.0} ms of processor time; \
         {datagrams} datagrams, {thrown_away} thrown away; {} different packets of Opus; {}",
        (since - begin).as_secs_f64() * 1e3,
        options.seconds,
        library.as_secs_f64() * 1e3,
        codec_time.as_secs_f64() * 1e3,
        different.len(),
        peak.split_whitespace().collect::<Vec<_>>().join(" "),
    );
}
