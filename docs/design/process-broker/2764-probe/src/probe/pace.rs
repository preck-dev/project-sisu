// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the graphics card gains (issue #2850): a clip is decoded at the pace at which a player
//! takes its pictures, in a child under the lockdown that is proposed for the card, and the
//! child reports the pictures that came late and the processor time.
//!
//! `media-lockdown-probe --pace <results.md> <name>,<pictures a second>=<clip>...`
//!
//! This is decoding only: no player, no colour conversion, nothing drawn.

use std::fmt::Write as _;
use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use std::{fs, ptr, thread};

use windows::Win32::Foundation::FILETIME;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BOX, D3D11_CPU_ACCESS_READ, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING, ID3D11Device, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_NV12, DXGI_SAMPLE_DESC};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes, GetSystemTimes};
use windows::core::{Interface, Result};

use super::{Clip, Decoder, said, take};

/// The lockdown of the kind for the card.
const LOCKDOWN: &str = "appcontainer,profile,job,job-ui,policies,no-new-code,system-fonts,no-child,strict-handles,desktop";

/// How many pictures the player holds: a picture is decoded no sooner than this many pictures
/// before it is due.
const QUEUE: u32 = 4;

/// The three ways, and then the same in reverse order, so that a drift of the machine shows.
const RUNS: &[(&str, &str)] = &[
    ("cpu", "processor"),
    ("card", "card, picture left there"),
    ("copy", "card, picture copied back"),
    ("copy", "card, picture copied back"),
    ("card", "card, picture left there"),
    ("cpu", "processor"),
];

const COLUMNS: &[(&str, &str)] = &[
    ("pictures", "pictures"),
    ("memory", "in card memory"),
    ("late", "late"),
    ("worst", "worst, ms late"),
    ("process", "processor time of the process, s"),
    ("machine", "busy time of all processors, s"),
    ("wall", "time, s"),
];

pub fn report(out: &str, clips: &[String]) {
    let mut report = String::new();
    for argument in clips {
        let (label, path) = argument.split_once('=').expect("name,fps=path");
        let (name, fps) = label.split_once(',').expect("name,fps");
        let clip = match super::demux(path) {
            Ok(clip) => clip,
            Err(error) => {
                let _ = writeln!(
                    report,
                    "### {label}\n\nThe clip could not be read: {error}\n"
                );
                continue;
            },
        };
        let data = std::env::temp_dir().join(format!("media-probe-{}-pace", std::process::id()));
        fs::write(&data, clip.to_bytes()).expect("the pictures are written");
        let _ = writeln!(
            report,
            "### {name} at {fps} pictures a second ({} pictures)\n",
            clip.samples.len()
        );
        let titles: Vec<&str> = COLUMNS.iter().map(|column| column.1).collect();
        let _ = writeln!(
            report,
            "| Decoded on | {} | card's decoder busy, %: mean, most |",
            titles.join(" | ")
        );
        let _ = writeln!(report, "|---|{}---|", "---|".repeat(COLUMNS.len()));
        for (how, title) in RUNS {
            let usage = Usage::watch();
            let cells = super::run(
                LOCKDOWN,
                &format!("pace:{fps}:{how}"),
                data.to_str().expect("a path"),
                COLUMNS,
                Duration::from_secs(180),
            );
            let usage = usage.map_or_else(|| "–".to_owned(), Usage::end);
            let _ = writeln!(report, "| {title} | {} | {usage} |", cells.join(" | "));
            println!("pace|{label}|{title}|{}|{usage}", cells.join("|"));
        }
        report.push('\n');
        let _ = fs::remove_file(&data);
        // Written after each clip, so that a run that is cut off has what it finished.
        fs::write(out, &report).expect("the results are written");
    }
    fs::write(out, report).expect("the results are written");
}

/// How busy the card's video decoder is, asked of `nvidia-smi` four times a second, where there
/// is one.
struct Usage {
    child: std::process::Child,
    lines: mpsc::Receiver<u32>,
}

impl Usage {
    fn watch() -> Option<Usage> {
        let mut child = Command::new("nvidia-smi")
            .args([
                "--query-gpu=utilization.decoder",
                "--format=csv,noheader,nounits",
                "-lms",
                "250",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
            .ok()?;
        let output = child.stdout.take()?;
        let (sender, lines) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(output)
                .lines()
                .map_while(std::io::Result::ok)
            {
                if let Ok(percent) = line.trim().parse() &&
                    sender.send(percent).is_err()
                {
                    break;
                }
            }
        });
        Some(Usage { child, lines })
    }

    fn end(mut self) -> String {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let seen: Vec<u32> = self.lines.iter().collect();
        match seen.iter().max() {
            Some(most) => format!("{}, {most}", seen.iter().sum::<u32>() / seen.len() as u32),
            None => "–".to_owned(),
        }
    }
}

fn seconds(time: FILETIME) -> f64 {
    ((u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime)) as f64 / 1e7
}

/// The processor time of this process, and of all that all processors did, up to now.
fn times() -> Result<(f64, f64)> {
    let mut of = [FILETIME::default(); 4];
    let mut all = [FILETIME::default(); 3];
    let [created, ended, kernel, user] = &mut of;
    let [idle, all_kernel, all_user] = &mut all;
    // SAFETY: plain calls that write the times where they are told to.
    unsafe {
        GetProcessTimes(GetCurrentProcess(), created, ended, kernel, user)?;
        GetSystemTimes(Some(idle), Some(all_kernel), Some(all_user))?;
    }
    Ok((
        seconds(of[2]) + seconds(of[3]),
        // The kernel's time holds the idle time.
        seconds(all[1]) + seconds(all[2]) - seconds(all[0]),
    ))
}

/// Wait until the card has finished `picture`: copy a corner of it into memory that the
/// processor reads.
fn finished(picture: &IMFSample, staging: &mut Option<ID3D11Texture2D>) -> Result<()> {
    // SAFETY: plain calls on COM objects; the corner is inside both textures.
    unsafe {
        let buffer: IMFDXGIBuffer = picture.GetBufferByIndex(0)?.cast()?;
        let mut raw = ptr::null_mut();
        buffer.GetResource(&ID3D11Texture2D::IID, &mut raw)?;
        let texture = ID3D11Texture2D::from_raw(raw);
        let device: ID3D11Device = texture.GetDevice()?;
        let context = device.GetImmediateContext()?;
        if staging.is_none() {
            let description = D3D11_TEXTURE2D_DESC {
                Width: 16,
                Height: 16,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_NV12,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_STAGING,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                ..Default::default()
            };
            device.CreateTexture2D(&description, None, Some(staging))?;
        }
        let staging = staging.as_ref().expect("a texture");
        let corner = D3D11_BOX {
            left: 0,
            top: 0,
            front: 0,
            right: 16,
            bottom: 16,
            back: 1,
        };
        context.CopySubresourceRegion(
            staging,
            0,
            0,
            0,
            0,
            &texture,
            buffer.GetSubresourceIndex()?,
            Some(&corner),
        );
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        context.Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
        context.Unmap(staging, 0);
        Ok(())
    }
}

/// In the child, after `enter`: the whole clip at `fps`, and the cells of its row.
pub fn decode(
    decoder: &Decoder,
    clip: &Clip,
    fps: f64,
    how: &str,
    say: &mut dyn FnMut(String),
) -> std::result::Result<(), String> {
    let period = Duration::from_secs_f64(1.0 / fps);
    let duration = (1e7 / fps) as i64;
    let transform = &decoder.transform;
    let mut input = clip.samples.iter().enumerate();
    let mut drained = false;
    let mut staging = None;
    let (mut pictures, mut late) = (0u32, 0u32);
    let mut worst = Duration::ZERO;
    let mut on_the_card = false;
    // When the first picture is due.
    let mut first_due: Option<Instant> = None;

    let failed =
        |error: windows::core::Error, after: u32| format!("{} after {after}", said(&error));
    let before = times().map_err(|error| said(&error))?;
    let started = Instant::now();
    // SAFETY: a plain call on a COM object.
    unsafe { transform.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0) }
        .map_err(|error| failed(error, 0))?;
    loop {
        if let Some(first_due) = first_due {
            let earliest = first_due + period * pictures - period * QUEUE;
            thread::sleep(earliest.saturating_duration_since(Instant::now()));
        }
        let picture = loop {
            if let Some(picture) = take(transform).map_err(|error| failed(error, pictures))? {
                break Some(picture);
            }
            // SAFETY: each input buffer is locked while exactly its length is written to it.
            let fed: Result<bool> = unsafe {
                match input.next() {
                    Some((index, bytes)) => (|| {
                        let buffer = MFCreateMemoryBuffer(bytes.len() as u32)?;
                        let mut data = ptr::null_mut();
                        buffer.Lock(&mut data, None, None)?;
                        ptr::copy_nonoverlapping(bytes.as_ptr(), data, bytes.len());
                        buffer.Unlock()?;
                        buffer.SetCurrentLength(bytes.len() as u32)?;
                        let sample = MFCreateSample()?;
                        sample.AddBuffer(&buffer)?;
                        sample.SetSampleTime(index as i64 * duration)?;
                        sample.SetSampleDuration(duration)?;
                        transform.ProcessInput(0, &sample, 0)?;
                        Ok(true)
                    })(),
                    None if !drained => {
                        drained = true;
                        transform
                            .ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0)
                            .map(|()| true)
                    },
                    None => Ok(false),
                }
            };
            if !fed.map_err(|error| failed(error, pictures))? {
                break None;
            }
        };
        let Some(picture) = picture else {
            break;
        };
        // SAFETY: plain calls on the sample that the decoder filled.
        on_the_card = unsafe {
            picture
                .GetBufferByIndex(0)
                .is_ok_and(|buffer| buffer.cast::<IMFDXGIBuffer>().is_ok())
        };
        if how == "card" {
            finished(&picture, &mut staging).map_err(|error| failed(error, pictures))?;
        } else {
            super::contents(&picture).map_err(|error| failed(error, pictures))?;
        }
        let now = Instant::now();
        match first_due {
            None => first_due = Some(now + period * QUEUE),
            Some(first_due) => {
                let due = first_due + period * pictures;
                if now > due {
                    late += 1;
                    worst = worst.max(now - due);
                }
            },
        }
        pictures += 1;
    }
    let wall = started.elapsed().as_secs_f64();
    let after = times().map_err(|error| said(&error))?;
    let memory = if on_the_card { "yes" } else { "no" };
    for (name, value) in [
        ("pictures", pictures.to_string()),
        ("memory", memory.to_owned()),
        ("late", late.to_string()),
        ("worst", worst.as_millis().to_string()),
        ("process", format!("{:.2}", after.0 - before.0)),
        ("machine", format!("{:.2}", after.1 - before.1)),
        ("wall", format!("{wall:.2}")),
    ] {
        say(format!("cell\t{name}\t{value}"));
    }
    Ok(())
}
