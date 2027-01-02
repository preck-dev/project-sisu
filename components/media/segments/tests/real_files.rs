/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The files that the `media-source` web platform tests append, made by common muxers. The
//! figures are what `ffprobe -show_packets` says of the same files.

use servo_media_segments::{
    Appended, Codec, Container, Error, Frame, Segment, SegmentBuffer, SegmentReader, Track,
    parse_type,
};

/// (frames, bytes, key frames, milliseconds from the first presentation time to the last) for
/// each track, by track number.
type Figures = &'static [(usize, usize, usize, i64)];

#[rustfmt::skip]
const FILES: &[(&str, Figures)] = &[
    ("mp4/test-a-128k-44100Hz-1ch.mp4", &[(88, 14893, 88, 2020)]),
    ("mp4/test-a-192k-44100Hz-1ch.mp4", &[(88, 15170, 88, 2020)]),
    ("mp4/test-a-1s.mp4", &[(46, 7757, 46, 1045)]),
    ("mp4/test-av-384k-44100Hz-1ch-320x240-30fps-10kfr.mp4", &[(60, 63337, 6, 1967), (88, 14893, 88, 2020)]),
    ("mp4/test-av-384k-44100Hz-1ch-640x480-30fps-10kfr.mp4", &[(60, 51246, 6, 1967), (88, 14893, 88, 2020)]),
    ("mp4/test-av-448k-44100Hz-1ch-640x480-30fps-10kfr.mp4", &[(60, 51443, 6, 1967), (88, 15170, 88, 2020)]),
    ("mp4/test-av-640k-44100Hz-1ch-640x480-30fps-10kfr.mp4", &[(60, 76943, 6, 1967), (88, 14893, 88, 2020)]),
    ("mp4/test-boxes-audio.mp4", &[(346, 61912, 346, 8011)]),
    ("mp4/test-boxes-video.mp4", &[(240, 340155, 1, 7967)]),
    ("mp4/test.mp4", &[(193, 180628, 9, 6407), (141, 846, 141, 6502)]),
    ("mp4/test-v-128k-320x240-24fps-8kfr.mp4", &[(48, 36679, 6, 1958)]),
    ("mp4/test-v-128k-320x240-30fps-10kfr.mp4", &[(60, 31854, 6, 1967)]),
    ("mp4/test-v-128k-640x480-30fps-10kfr.mp4", &[(60, 25609, 6, 1967)]),
    ("mp4/test-v-1s-blue.mp4", &[(30, 1491, 1, 967)]),
    ("mp4/test-v-256k-320x240-30fps-10kfr.mp4", &[(60, 53138, 6, 1967)]),
    ("webm/test-a-128k-44100Hz-1ch.webm", &[(95, 4919, 95, 2020)]),
    ("webm/test-a-192k-44100Hz-1ch.webm", &[(95, 5321, 95, 2020)]),
    ("webm/test-a-1s.webm", &[(47, 7520, 47, 920)]),
    ("webm/test-av-384k-44100Hz-1ch-320x240-30fps-10kfr.webm", &[(60, 66280, 6, 1967), (95, 4919, 95, 2020)]),
    ("webm/test-av-384k-44100Hz-1ch-640x480-30fps-10kfr.webm", &[(60, 70459, 6, 1967), (95, 4919, 95, 2020)]),
    ("webm/test-av-448k-44100Hz-1ch-640x480-30fps-10kfr.webm", &[(60, 70341, 6, 1967), (95, 5321, 95, 2020)]),
    ("webm/test-av-640k-44100Hz-1ch-640x480-30fps-10kfr.webm", &[(60, 122263, 6, 1967), (95, 4919, 95, 2020)]),
    ("webm/test-v-128k-320x240-24fps-8kfr.webm", &[(48, 37279, 6, 1958)]),
    ("webm/test-v-128k-320x240-30fps-10kfr.webm", &[(60, 38235, 6, 1967)]),
    ("webm/test-v-128k-640x480-30fps-10kfr.webm", &[(60, 47179, 6, 1967)]),
    ("webm/test-v-1s-blue.webm", &[(30, 571, 1, 967)]),
    ("webm/test-v-256k-320x240-30fps-10kfr.webm", &[(60, 63313, 6, 1967)]),
    // The text track of this one is passed over.
    ("webm/test-vp8-vorbis-webvtt.webm", &[(182, 114791, 2, 6009), (263, 21417, 263, 6084)]),
    ("webm/test-vp9.webm", &[(48, 43347, 1, 1958)]),
    ("webm/test.webm", &[(193, 183207, 9, 6407), (282, 282, 282, 6508)]),
];

fn load(name: &str) -> (Container, Vec<u8>) {
    let container = if name.ends_with(".mp4") {
        Container::Mp4
    } else {
        Container::WebM
    };
    let path = format!(
        "{}/../../../tests/wpt/tests/media-source/{name}",
        env!("CARGO_MANIFEST_DIR")
    );
    (container, std::fs::read(path).unwrap())
}

/// Appends the file in pieces of `step` bytes.
fn read(name: &str, step: usize) -> (Vec<Track>, Vec<Frame>) {
    let (container, bytes) = load(name);
    let mut reader = SegmentReader::new(container);
    let mut out = Vec::new();
    for piece in bytes.chunks(step) {
        reader.append(piece, &mut out).unwrap();
    }
    reader.flush(&mut out);
    assert_eq!(reader.held(), 0, "{name}: bytes left over");
    let mut tracks = Vec::new();
    let mut frames = Vec::new();
    for segment in out {
        match segment {
            Segment::Init(init) => tracks = init.tracks,
            Segment::Frame(frame) => frames.push(frame),
        }
    }
    (tracks, frames)
}

fn figures(tracks: &[Track], frames: &[Frame]) -> Vec<(usize, usize, usize, i64)> {
    let mut sorted: Vec<&Track> = tracks.iter().collect();
    sorted.sort_by_key(|track| track.id);
    sorted
        .iter()
        .filter_map(|track| {
            let of_track: Vec<&Frame> = frames.iter().filter(|f| f.track == track.id).collect();
            let times = of_track.iter().map(|frame| frame.presentation_time);
            let span = times.clone().max()? - times.min()?;
            let scale = i64::from(track.timescale);
            Some((
                of_track.len(),
                of_track.iter().map(|frame| frame.data.len()).sum(),
                of_track.iter().filter(|frame| frame.key).count(),
                (span * 1000 + scale / 2) / scale,
            ))
        })
        .collect()
}

#[test]
fn every_file_gives_the_frames_that_ffprobe_counts() {
    for (name, expected) in FILES {
        let (tracks, frames) = read(name, usize::MAX);
        assert_eq!(figures(&tracks, &frames), *expected, "{name}");
        // The muxer of one file gave its last frame a duration of 0, and the reader says so.
        let without_duration = usize::from(*name == "mp4/test-boxes-video.mp4");
        assert_eq!(
            frames.iter().filter(|frame| frame.duration <= 0).count(),
            without_duration,
            "{name}"
        );
    }
}

#[test]
fn pieces_of_any_size_give_the_same_frames() {
    for (name, _) in FILES {
        let whole = read(name, usize::MAX);
        for step in [1009, 4096] {
            assert_eq!(read(name, step), whole, "{name} in pieces of {step}");
        }
    }
    for name in [
        "mp4/test-v-1s-blue.mp4",
        "webm/test-v-1s-blue.webm",
        "webm/test-a-1s.webm",
    ] {
        assert_eq!(read(name, 1), read(name, usize::MAX), "{name} byte by byte");
    }
}

#[test]
fn the_tracks_say_what_they_hold() {
    let (tracks, _) = read("mp4/test.mp4", usize::MAX);
    assert_eq!(tracks[0].codec, Codec::H264);
    assert!(tracks[0].width > 0 && tracks[0].height > 0);
    assert!(!tracks[0].codec_data.is_empty());
    assert_eq!(tracks[1].codec, Codec::Aac);
    assert!(tracks[1].sample_rate > 0 && tracks[1].channels > 0);
    assert!(!tracks[1].codec_data.is_empty());

    let (tracks, _) = read("mp4/test-two-audiotracks-opus.mp4", usize::MAX);
    assert_eq!(tracks.len(), 2);
    assert!(tracks.iter().all(|track| track.codec == Codec::Opus));
    assert!(
        tracks
            .iter()
            .all(|track| track.codec_data.starts_with(b"OpusHead"))
    );

    let (tracks, _) = read("webm/test.webm", usize::MAX);
    assert_eq!(tracks[0].codec, Codec::Vp8);
    assert_eq!(tracks[1].codec, Codec::Vorbis);
    assert!(!tracks[1].codec_data.is_empty());
    assert!(tracks[1].sample_rate > 0 && tracks[1].channels > 0);

    let (tracks, _) = read("webm/test-a-1s.webm", usize::MAX);
    assert_eq!(tracks[0].codec, Codec::Opus);
}

#[test]
fn an_initialization_segment_and_a_media_segment_in_files_of_their_own() {
    let (_, init) = load("mp4/h264-starvation-init.mp4");
    let (_, media) = load("mp4/h264-starvation-media.mp4");
    let mut reader = SegmentReader::new(Container::Mp4);
    let mut out = Vec::new();
    reader.append(&init, &mut out).unwrap();
    assert!(matches!(out[..], [Segment::Init(_)]));
    reader.append(&media, &mut out).unwrap();
    assert!(out.len() > 1);
}

/// A stand-in for the fuzz target: cut and damaged files must end in frames or an error, never
/// in a panic or in more bytes of frames than were put in.
#[test]
fn damaged_files_do_not_panic() {
    let mut seed = 0x2545_f491_4f6c_dd1du64;
    let mut random = move |below: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % below as u64) as usize
    };
    for name in [
        "mp4/test-a-1s.mp4",
        "mp4/test-v-1s-blue.mp4",
        "webm/test-a-1s.webm",
        "webm/test-v-1s-blue.webm",
    ] {
        let (container, bytes) = load(name);
        for _ in 0..3000 {
            let mut damaged = bytes.clone();
            for _ in 0..=random(4) {
                let at = random(damaged.len());
                match random(4) {
                    0 => damaged[at] ^= 1 << random(8),
                    1 => damaged[at] = 0xff,
                    2 => damaged.truncate(at + 1),
                    _ => {
                        let end = (at + 4).min(damaged.len());
                        damaged[at..end].fill(0);
                    },
                }
            }
            let mut reader = SegmentReader::new(container);
            let mut out = Vec::new();
            let step = 1 + random(700);
            for piece in damaged.chunks(step) {
                if reader.append(piece, &mut out).is_err() {
                    break;
                }
            }
            reader.flush(&mut out);
            let framed: usize = out
                .iter()
                .map(|segment| match segment {
                    Segment::Frame(frame) => frame.data.len(),
                    Segment::Init(_) => 0,
                })
                .sum();
            assert!(framed <= damaged.len(), "{name}");
        }
    }
}

#[test]
fn a_buffer_of_sound_takes_no_pictures_and_keeps_its_number_of_tracks() {
    let append =
        |buffer: &mut SegmentBuffer, name| buffer.append(&load(name).1, &mut Appended::default());
    let new = |media_type| SegmentBuffer::new(parse_type(media_type).unwrap());

    let mut sound = new("audio/webm; codecs=vorbis");
    assert_eq!(
        append(&mut sound, "webm/test-v-1s-blue.webm"),
        Err(Error::Unsupported("a track that the type does not allow"))
    );

    let mut both = new("video/mp4; codecs=mp4a.40.2");
    append(&mut both, "mp4/test-a-1s.mp4").unwrap();
    assert_eq!(
        append(
            &mut both,
            "mp4/test-av-384k-44100Hz-1ch-320x240-30fps-10kfr.mp4"
        ),
        Err(Error::Broken(
            "the tracks differ from the first initialization segment"
        ))
    );
}
