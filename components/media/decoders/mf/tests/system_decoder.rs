// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Windows' decoders in the process that they run in: this program reads clips of the web
//! platform tests, starts itself as a media process under `SystemDecoderLockdown`, and has that
//! process decode them. A program of its own, without the test harness, because of that child.

#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
fn main() {
    windows::main();
}

#[cfg(windows)]
mod windows {
    use std::io::Cursor;
    use std::ops::ControlFlow;
    use std::path::Path;
    use std::process::Command;
    use std::sync::Arc;
    use std::time::Duration;

    use ipc_channel::ipc::{self, IpcSender};
    use preck_process::{
        CONTENT_PROCESS_ARGUMENT, ChildKind, Confinement, Launcher, SystemDecoderLockdown,
        enter_with, lockdown_for_this_system,
    };
    use serde::{Deserialize, Serialize};
    use servo_media_mf::nv12::Picture;
    use servo_media_mf::{AacDecoder, Error, H264Decoder, MediaFoundation, Pcm};
    use servo_media_rust::reader::Reader;
    use symphonia::core::codecs::CodecParameters;

    /// H.264 of 400 by 300, red, then of 200 by 150, green.
    const RESIZED: &[u8] =
        include_bytes!("../../../../../tests/wpt/tests/media/400x300-red-resize-200x150-green.mp4");
    /// H.264 with AAC.
    const WITH_SOUND: &[u8] = include_bytes!("../../../../../tests/wpt/tests/media/movie_5.mp4");

    /// The packets of one track, with their times in units of 100 ns.
    type Packets = Vec<(Vec<u8>, i64)>;

    #[derive(Default, Deserialize, Serialize)]
    struct Clip {
        /// The `avcC` box, the width, the height and the packets.
        video: Option<(Vec<u8>, u32, u32, Packets)>,
        /// The `AudioSpecificConfig`, the rate, the channels and the packets.
        audio: Option<(Vec<u8>, u32, u32, Packets)>,
    }

    #[derive(Deserialize, Serialize)]
    struct Job {
        clips: Vec<Clip>,
        report: IpcSender<Report>,
    }

    /// What a caller that stops a decoder gets.
    #[derive(Debug, Deserialize, Serialize)]
    struct Stops {
        /// For pictures in `decode`, pictures in `finish` and sound: how often the decoder
        /// called when it was told to stop at once (once is right), and whether the call said
        /// so.
        stopped: [(usize, bool); 3],
        /// The pictures and the samples of each channel that the same decoders give for the
        /// whole clip afterwards.
        pictures_after: usize,
        samples_after: usize,
        /// The pictures from one sample that holds all packets of the clip.
        joined: usize,
    }

    type Report = Result<(Vec<Decoded>, Stops), String>;

    /// What came out of one clip.
    #[derive(Debug, Default, Deserialize, PartialEq, Serialize)]
    struct Decoded {
        /// The sizes of the pictures, with how many of each came one after the other, and the
        /// means of the three planes of the last of them (the first green picture of the clip
        /// with two sizes is black).
        pictures: Vec<(usize, usize, usize, [u32; 3])>,
        /// The time of every picture, in units of 100 ns.
        times: Vec<i64>,
        /// Whether the planes of every picture have the size that its width and height give.
        planes_fit: bool,
        rate: u32,
        channels: u32,
        /// Samples of each channel.
        samples: usize,
        loudest: f32,
    }

    fn demux(file: &[u8]) -> Clip {
        let mut reader = Reader::open(Box::new(Cursor::new(file.to_vec()))).expect("an MP4 file");
        let mut clip = Clip::default();
        let (mut video, mut audio) = (None, None);
        for track in reader.tracks() {
            match &track.codec_params {
                Some(CodecParameters::Video(parameters)) => {
                    video = Some(track.id);
                    clip.video = Some((
                        parameters.extra_data[0].data.to_vec(),
                        parameters.width.expect("a width").into(),
                        parameters.height.expect("a height").into(),
                        Vec::new(),
                    ));
                },
                Some(CodecParameters::Audio(parameters)) => {
                    audio = Some(track.id);
                    clip.audio = Some((
                        parameters.extra_data.as_ref().expect("a config").to_vec(),
                        parameters.sample_rate.expect("a rate"),
                        parameters.channels.as_ref().expect("channels").count() as u32,
                        Vec::new(),
                    ));
                },
                _ => {},
            }
        }
        while let Some(read) = reader.next_packet().expect("a packet") {
            let time = (read.time.expect("a time") * 1e7) as i64;
            let packet = (read.packet.data.to_vec(), time);
            if Some(read.packet.track_id) == video {
                clip.video.as_mut().expect("video").3.push(packet);
            } else if Some(read.packet.track_id) == audio {
                clip.audio.as_mut().expect("audio").3.push(packet);
            }
        }
        clip
    }

    fn note(decoded: &mut Decoded, picture: Picture) -> ControlFlow<()> {
        let (width, height) = (picture.width, picture.height);
        let chroma = width.div_ceil(2) * height.div_ceil(2);
        decoded.planes_fit &= picture.planes[0].len() == width * height &&
            picture.planes[1].len() == chroma &&
            picture.planes[2].len() == chroma;
        decoded.times.push(picture.time);
        let mean = |plane: &Vec<u8>| {
            let sum: u64 = plane.iter().map(|byte| u64::from(*byte)).sum();
            (sum / plane.len().max(1) as u64) as u32
        };
        let [luma, blue, red] = &picture.planes;
        let means = [mean(luma), mean(blue), mean(red)];
        match decoded.pictures.last_mut() {
            Some(run) if (run.0, run.1) == (width, height) => {
                run.2 += 1;
                run.3 = means;
            },
            _ => decoded.pictures.push((width, height, 1, means)),
        }
        ControlFlow::Continue(())
    }

    fn decode(media_foundation: &MediaFoundation, clip: &Clip) -> Result<Decoded, Error> {
        let mut decoded = Decoded {
            planes_fit: true,
            ..Decoded::default()
        };
        if let Some((avcc, width, height, packets)) = &clip.video {
            let mut decoder = H264Decoder::new(media_foundation, avcc, *width, *height)?;
            for (packet, time) in packets {
                decoder.decode(packet, *time, |picture| note(&mut decoded, picture))?;
            }
            decoder.finish(|picture| note(&mut decoded, picture))?;
        }
        if let Some((config, rate, channels, packets)) = &clip.audio {
            let mut decoder = AacDecoder::new(media_foundation, config, *rate, *channels)?;
            let mut take = |pcm: Pcm| {
                (decoded.rate, decoded.channels) = (pcm.rate, pcm.channels);
                decoded.samples += pcm.samples.len() / pcm.channels as usize;
                decoded.loudest = pcm
                    .samples
                    .iter()
                    .fold(decoded.loudest, |loudest, s| s.abs().max(loudest));
                ControlFlow::Continue(())
            };
            for (packet, time) in packets {
                decoder.decode(packet, *time, &mut take)?;
            }
            decoder.finish(&mut take)?;
        }
        Ok(decoded)
    }

    /// Stops the decoders of a clip with both tracks, uses them again, and gives one decoder
    /// the whole video track as one sample.
    fn stops(media_foundation: &MediaFoundation, clip: &Clip) -> Result<Stops, Error> {
        let (avcc, width, height, packets) = clip.video.as_ref().expect("video");
        let mut stopped = [(0, false); 3];
        let mut decoder = H264Decoder::new(media_foundation, avcc, *width, *height)?;

        // At the first picture that `decode` gives.
        let mut calls = 0;
        for (packet, time) in packets {
            let result = decoder.decode(packet, *time, |_| {
                calls += 1;
                ControlFlow::Break(())
            });
            if calls > 0 {
                stopped[0] = (calls, matches!(result, Err(Error::Stopped)));
                break;
            }
            result?;
        }

        // At the first picture that `finish` gives.
        decoder.flush()?;
        for (packet, time) in packets {
            decoder.decode(packet, *time, |_| ControlFlow::Continue(()))?;
        }
        let mut calls = 0;
        let result = decoder.finish(|_| {
            calls += 1;
            ControlFlow::Break(())
        });
        stopped[1] = (calls, matches!(result, Err(Error::Stopped)));

        let mut pictures_after = 0;
        let mut count = |_| {
            pictures_after += 1;
            ControlFlow::Continue(())
        };
        for (packet, time) in packets {
            decoder.decode(packet, *time, &mut count)?;
        }
        decoder.finish(&mut count)?;

        let (config, rate, channels, frames) = clip.audio.as_ref().expect("audio");
        let mut sound = AacDecoder::new(media_foundation, config, *rate, *channels)?;
        let mut calls = 0;
        for (frame, time) in frames {
            let result = sound.decode(frame, *time, |_| {
                calls += 1;
                ControlFlow::Break(())
            });
            if calls > 0 {
                stopped[2] = (calls, matches!(result, Err(Error::Stopped)));
                break;
            }
            result?;
        }
        let mut samples_after = 0;
        let mut count = |pcm: Pcm| {
            samples_after += pcm.samples.len() / pcm.channels as usize;
            ControlFlow::Continue(())
        };
        for (frame, time) in frames {
            sound.decode(frame, *time, &mut count)?;
        }
        sound.finish(&mut count)?;

        // A length goes before each unit, so samples can be put one after the other.
        let all: Vec<u8> = packets.iter().flat_map(|packet| packet.0.clone()).collect();
        let mut decoder = H264Decoder::new(media_foundation, avcc, *width, *height)?;
        let mut joined = 0;
        let mut count = |_| {
            joined += 1;
            ControlFlow::Continue(())
        };
        decoder.decode(&all, 0, &mut count)?;
        decoder.finish(&mut count)?;

        Ok(Stops {
            stopped,
            pictures_after,
            samples_after,
            joined,
        })
    }

    /// Bytes that are no H.264 and no AAC, then the clip again: the decoders say no or give
    /// nothing, and the process goes on.
    fn broken(media_foundation: &MediaFoundation, clip: &Clip) -> Result<(), Error> {
        let noise: Vec<u8> = (0..4096u32).map(|i| (i * 131 % 251) as u8).collect();
        if let Some((avcc, width, height, _)) = &clip.video {
            let mut decoder = H264Decoder::new(media_foundation, avcc, *width, *height)?;
            let ignore = |_| ControlFlow::Continue(());
            if decoder.decode(&noise, 0, ignore).is_ok() {
                return Err(Error::Output);
            }
            // A unit of the right length with nothing in it that a decoder knows.
            let mut unit = (noise.len() as u32).to_be_bytes().to_vec();
            unit.extend_from_slice(&noise);
            let _ = decoder.decode(&unit, 0, ignore);
            let _ = decoder.finish(ignore);
        }
        if let Some((config, rate, channels, _)) = &clip.audio {
            let mut decoder = AacDecoder::new(media_foundation, config, *rate, *channels)?;
            let ignore = |_| ControlFlow::Continue(());
            let _ = decoder.decode(&noise[..512], 0, ignore);
            let _ = decoder.finish(ignore);
        }
        Ok(())
    }

    fn child(token: String) {
        let lockdown = lockdown_for_this_system();
        let job: Job = enter_with(token, lockdown.as_deref())
            .expect("the child enters its lockdown")
            .started()
            .expect("the child starts");
        let decoded = MediaFoundation::start().and_then(|media_foundation| {
            for clip in &job.clips {
                broken(&media_foundation, clip)?;
            }
            let decoded = job
                .clips
                .iter()
                .map(|clip| decode(&media_foundation, clip))
                .collect::<Result<Vec<_>, _>>()?;
            // The clip with sound.
            Ok((decoded, stops(&media_foundation, &job.clips[1])?))
        });
        job.report
            .send(decoded.map_err(|error| error.to_string()))
            .expect("the report is sent");
    }

    /// A copy of this program in a folder that every AppContainer may read: it can run no other.
    fn copy_for_app_containers(folder: &Path) -> std::path::PathBuf {
        let status = Command::new("icacls")
            .arg(folder)
            .args(["/grant", "*S-1-15-2-1:(OI)(CI)(RX)", "/Q"])
            .status()
            .expect("icacls runs");
        assert!(status.success(), "icacls: {status}");
        let copy = folder.join("system-decoder-test.exe");
        std::fs::copy(std::env::current_exe().expect("this program"), &copy).expect("a copy");
        copy
    }

    pub(super) fn main() {
        let arguments: Vec<String> = std::env::args().skip(1).collect();
        if let [argument, token] = arguments.as_slice() &&
            argument == CONTENT_PROCESS_ARGUMENT
        {
            return child(token.clone());
        }

        // The first process is in no AppContainer, so it gets no decoder.
        assert!(
            matches!(MediaFoundation::start(), Err(Error::NotInAppContainer)),
            "a decoder could be made outside an AppContainer"
        );

        let folder = tempfile::tempdir().expect("a folder");
        let program = copy_for_app_containers(folder.path());
        let clips = vec![demux(RESIZED), demux(WITH_SOUND)];
        let times = |clip: &Clip| -> Vec<i64> {
            let packets = &clip.video.as_ref().expect("video").3;
            packets.iter().map(|packet| packet.1).collect()
        };
        // Neither clip puts its pictures in another order than its packets.
        let (resized_times, sound_times) = (times(&clips[0]), times(&clips[1]));
        let (resized_packets, sound_pictures) = (resized_times.len(), sound_times.len());
        let (_, rate, channels, sound) = clips[1].audio.as_ref().expect("audio");
        let (rate, channels, frames) = (*rate, *channels, sound.len());

        let (report, reports) = ipc::channel().expect("a channel");
        let mut process = Launcher::new()
            .lockdown(Some(Arc::new(SystemDecoderLockdown::new())))
            .program(Some(program))
            .spawn(
                ChildKind::Media,
                Confinement::LockedDown,
                Job { clips, report },
            )
            .expect("the launcher starts the decoder's process");
        let decoded = reports
            .try_recv_timeout(Duration::from_secs(60))
            .expect("the decoder's process answers");
        process.kill();
        let (decoded, stops) = decoded.expect("the clips are decoded");
        println!("{decoded:?}");
        println!("{stops:?}");

        let [resized, with_sound] = decoded.as_slice() else {
            panic!("two clips");
        };
        assert!(resized.planes_fit && with_sound.planes_fit);
        assert_eq!(resized.times, resized_times);
        assert_eq!(with_sound.times, sound_times);

        // Told to stop, a decoder gives nothing more, says so, and can be used again.
        assert_eq!(stops.stopped, [(1, true); 3]);
        // One sample can hold many pictures, and one call then gives all of them: this is why
        // the caller can stop the decoder.
        assert_eq!(stops.joined, sound_pictures);
        assert_eq!(stops.pictures_after, sound_pictures);
        assert!(
            stops.samples_after.abs_diff(frames * 1024) <= 2048,
            "{} samples after a stop",
            stops.samples_after
        );

        // Both sizes, each cropped out of the decoder's frame, every packet a picture.
        let sizes: Vec<_> = resized.pictures.iter().map(|run| (run.0, run.1)).collect();
        assert_eq!(sizes, [(400, 300), (200, 150)]);
        let pictures: usize = resized.pictures.iter().map(|run| run.2).sum();
        assert_eq!(pictures, resized_packets);
        // Red, then green: the red difference is high in the one and low in the other.
        let (red, green) = (resized.pictures[0].3, resized.pictures[1].3);
        assert!(red[2] > 200 && red[1] < 130, "not red: {red:?}");
        assert!(green[2] < 110 && green[1] < 130, "not green: {green:?}");

        let pictures: usize = with_sound.pictures.iter().map(|run| run.2).sum();
        assert_eq!(pictures, sound_pictures);
        assert_eq!((with_sound.rate, with_sound.channels), (rate, channels));
        // A frame of AAC is 1024 samples of each channel.
        assert!(
            with_sound.samples.abs_diff(frames * 1024) <= 2048,
            "{} samples of {frames} frames",
            with_sound.samples
        );
        assert!(
            with_sound.loudest > 0.01 && with_sound.loudest <= 1.5,
            "loudest: {}",
            with_sound.loudest
        );
        println!("Windows' decoders under the lockdown of their process: ok");
    }
}
