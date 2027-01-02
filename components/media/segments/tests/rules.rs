/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Streams written by hand, for the rules and the limits that real files do not reach.

use servo_media_segments::{
    Appended, Change, Container, Error, Frame, MAX_FRAMES, MAX_INIT_SEGMENT, MAX_MEDIA_SEGMENT,
    MAX_SOUND_BYTES, MediaType, Segment, SegmentBuffer, SegmentReader, Update, buffered_by_all,
    parse_type,
};

fn cat(parts: &[&[u8]]) -> Vec<u8> {
    parts.concat()
}

fn words(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|word| word.to_be_bytes()).collect()
}

fn frames(out: &[Segment]) -> Vec<&Frame> {
    out.iter()
        .filter_map(|segment| match segment {
            Segment::Frame(frame) => Some(frame),
            Segment::Init(_) => None,
        })
        .collect()
}

fn read(container: Container, bytes: &[u8]) -> (Result<(), Error>, Vec<Segment>) {
    let mut out = Vec::new();
    let result = SegmentReader::new(container).append(bytes, &mut out);
    (result, out)
}

fn boxed(kind: &str, body: &[u8]) -> Vec<u8> {
    cat(&[&words(&[body.len() as u32 + 8]), kind.as_bytes(), body])
}

fn trak(id: u32, format: &str) -> Vec<u8> {
    trak_of(id, format, &[])
}

/// `inside` is the boxes in the sample entry.
fn trak_of(id: u32, format: &str, inside: &[u8]) -> Vec<u8> {
    let entry = boxed(format, &cat(&[&[0; 28], inside]));
    let stsd = boxed("stsd", &cat(&[&words(&[0, 1]), &entry]));
    let minf = boxed("minf", &boxed("stbl", &stsd));
    let hdlr = boxed("hdlr", &cat(&[&words(&[0, 0]), b"soun"]));
    let mdhd = boxed("mdhd", &words(&[0, 0, 0, 1000, 0]));
    let tkhd = boxed("tkhd", &words(&[0, 0, 0, id]));
    let mdia = boxed("mdia", &cat(&[&hdlr, &mdhd, &minf]));
    boxed("trak", &cat(&[&tkhd, &mdia]))
}

/// An initialization segment with one sound track for each format, numbered from 1.
fn moov(formats: &[&str]) -> Vec<u8> {
    let mut body = Vec::new();
    let mut mvex = Vec::new();
    for (index, format) in formats.iter().enumerate() {
        let id = index as u32 + 1;
        body.extend(trak(id, format));
        mvex.extend(boxed("trex", &words(&[0, id, 1, 20, 0, 0])));
    }
    body.extend(boxed("mvex", &mvex));
    boxed("moov", &body)
}

/// A movie fragment of track 1 and its data. `tfhd` is the flags of that box, `offsets` is added
/// to the true offset of the data, `sizes` are the frames.
fn fragment(tfhd: u32, offsets: i32, sizes: &[u32], data: usize) -> Vec<u8> {
    fragment_of(1, tfhd, offsets, sizes, data)
}

fn fragment_of(track: u32, tfhd: u32, offsets: i32, sizes: &[u32], data: usize) -> Vec<u8> {
    let build = |offset: u32| {
        let tfhd = boxed("tfhd", &words(&[tfhd, track]));
        let tfdt = boxed("tfdt", &words(&[0, 500]));
        let mut trun = words(&[0x201, sizes.len() as u32, offset]);
        trun.extend(words(sizes));
        let trun = boxed("trun", &trun);
        boxed("moof", &boxed("traf", &cat(&[&tfhd, &tfdt, &trun])))
    };
    let offset = (build(0).len() as i32 + 8 + offsets) as u32;
    cat(&[&build(offset), &boxed("mdat", &vec![7; data])])
}

fn mp4(media: &[u8]) -> (Result<(), Error>, Vec<Segment>) {
    read(Container::Mp4, &cat(&[&moov(&["Opus"]), media]))
}

#[test]
fn an_mp4_fragment_gives_its_frames_with_their_times() {
    let (result, out) = mp4(&fragment(0x02_0000, 0, &[3, 4], 7));
    assert_eq!(result, Ok(()));
    let frames = frames(&out);
    assert_eq!(frames.len(), 2);
    assert_eq!((frames[0].decode_time, frames[1].decode_time), (500, 520));
    assert_eq!((frames[0].duration, frames[1].data.len()), (20, 4));
}

#[test]
fn an_mp4_frame_stays_inside_its_media_data() {
    let outside = Err(Error::Broken("a frame lies outside its media data"));
    assert_eq!(mp4(&fragment(0x02_0000, -1, &[3], 7)).0, outside);
    assert_eq!(mp4(&fragment(0x02_0000, 5, &[3], 7)).0, outside);
    assert_eq!(mp4(&fragment(0x02_0000, -100_000, &[3], 7)).0, outside);
    assert_eq!(mp4(&fragment(0x02_0000, 0, &[u32::MAX], 7)).0, outside);
}

#[test]
fn mp4_frames_do_not_share_their_bytes() {
    // Two runs over the same data would give twice the bytes that came.
    let tfhd = boxed("tfhd", &words(&[0x02_0000, 1]));
    let tfdt = boxed("tfdt", &words(&[0, 0]));
    let build = |offset: u32| {
        let trun = boxed("trun", &words(&[0x201, 1, offset, 100]));
        boxed("moof", &boxed("traf", &cat(&[&tfhd, &tfdt, &trun, &trun])))
    };
    let offset = build(0).len() as u32 + 8;
    let media = cat(&[&build(offset), &boxed("mdat", &[0; 100])]);
    assert_eq!(
        mp4(&media).0,
        Err(Error::Broken("a frame lies outside its media data"))
    );
}

#[test]
fn an_mp4_fragment_counts_from_itself() {
    assert_eq!(
        mp4(&fragment(0x02_0001, 0, &[3], 7)).0,
        Err(Error::Broken(
            "a fragment counts from the start of the file"
        ))
    );
    assert!(mp4(&fragment(0, 0, &[3], 7)).0.is_ok());
}

#[test]
fn an_mp4_movie_fragment_says_where_each_track_counts_from() {
    let traf = |flags: u32| boxed("traf", &boxed("tfhd", &words(&[flags, 1])));
    let media = |trafs: &[u8]| cat(&[&boxed("moof", trafs), &boxed("mdat", &[])]);
    assert_eq!(
        mp4(&media(&[])).0,
        Err(Error::Broken("a movie fragment has no track fragment"))
    );
    assert_eq!(
        mp4(&media(&cat(&[&traf(0), &traf(0x02_0000)]))).0,
        Err(Error::Broken(
            "a fragment counts from the fragment before it"
        ))
    );
}

#[test]
fn one_append_gives_a_limited_number_of_mp4_frames() {
    // A run with no field for each frame, and frames of no bytes.
    let tfhd = boxed("tfhd", &words(&[0x02_0000, 1]));
    let tfdt = boxed("tfdt", &words(&[0, 0]));
    let build = |offset: u32| {
        let trun = boxed("trun", &words(&[0x1, 300_000, offset]));
        boxed("moof", &boxed("traf", &cat(&[&tfhd, &tfdt, &trun])))
    };
    let offset = build(0).len() as u32 + 8;
    let media = cat(&[&build(offset), &boxed("mdat", &[])]);
    let mut reader = SegmentReader::new(Container::Mp4);
    reader.append(&moov(&["Opus"]), &mut Vec::new()).unwrap();
    // The limit is on one call, not on the stream.
    for _ in 0..2 {
        assert_eq!(reader.append(&media, &mut Vec::new()), Ok(()));
    }
    assert_eq!(
        reader.append(&cat(&[&media, &media]), &mut Vec::new()),
        Err(Error::TooLarge("the number of frames in one append"))
    );
}

#[test]
fn mp4_segments_are_limited() {
    let header = |size: usize, kind: &str| cat(&[&words(&[size as u32]), kind.as_bytes()]);
    let (result, _) = read(Container::Mp4, &header(MAX_INIT_SEGMENT + 1, "moov"));
    assert_eq!(result, Err(Error::TooLarge("the initialization segment")));
    let too_large = Err(Error::TooLarge("a media segment"));
    assert_eq!(mp4(&header(MAX_MEDIA_SEGMENT + 1, "moof")).0, too_large);
    let media = cat(&[&boxed("moof", &[]), &header(MAX_MEDIA_SEGMENT, "mdat")]);
    assert_eq!(mp4(&media).0, too_large);
    // A run that has no field for each frame could ask for any number of them.
    let tfhd = boxed("tfhd", &words(&[0x02_0000, 1]));
    let tfdt = boxed("tfdt", &words(&[0, 0]));
    let trun = boxed("trun", &words(&[0, u32::MAX]));
    let moof = boxed("moof", &boxed("traf", &cat(&[&tfhd, &tfdt, &trun])));
    let media = cat(&[&moof, &boxed("mdat", &[])]);
    assert_eq!(
        mp4(&media).0,
        Err(Error::TooLarge("the number of frames in a segment"))
    );
}

#[test]
fn an_mp4_stream_has_at_most_two_tracks() {
    let (result, _) = read(Container::Mp4, &moov(&["Opus", "Opus", "Opus"]));
    assert_eq!(result, Err(Error::TooLarge("the number of tracks")));
}

#[test]
fn encrypted_mp4_tracks_are_not_read() {
    let (result, _) = read(Container::Mp4, &moov(&["enca"]));
    assert_eq!(result, Err(Error::Unsupported("encrypted frames")));
}

#[test]
fn an_error_stays_until_the_reader_is_reset() {
    let mut reader = SegmentReader::new(Container::Mp4);
    let mut out = Vec::new();
    reader.append(&moov(&["Opus"]), &mut out).unwrap();
    let media = fragment(0x02_0000, 0, &[3], 3);
    let error = reader.append(&[0; 8], &mut out).unwrap_err();
    assert_eq!(reader.append(&media, &mut out), Err(error));
    reader.reset();
    // The tracks of the initialization segment are still known.
    reader.append(&media, &mut out).unwrap();
    assert_eq!(frames(&out).len(), 1);
}

#[test]
fn a_reset_drops_the_segment_that_has_not_arrived() {
    let mut reader = SegmentReader::new(Container::Mp4);
    let mut out = Vec::new();
    reader.append(&moov(&["Opus"]), &mut out).unwrap();
    let media = fragment(0x02_0000, 0, &[3], 3);
    reader.append(&media[..media.len() - 1], &mut out).unwrap();
    assert_eq!(reader.held(), media.len() - 1);
    reader.reset();
    assert_eq!(reader.held(), 0);
    reader.append(&media, &mut out).unwrap();
    assert_eq!(frames(&out).len(), 1);
}

/// An element with a length of eight bytes.
fn element(id: u32, body: &[u8]) -> Vec<u8> {
    let id = id.to_be_bytes();
    let start = id.iter().position(|byte| *byte != 0).unwrap();
    let length = (body.len() as u64 | 1 << 56).to_be_bytes();
    cat(&[&id[start..], &length, body])
}

/// An element of unknown length, without its body.
fn open(id: u32) -> Vec<u8> {
    let mut bytes = element(id, &[]);
    let end = bytes.len();
    bytes[end - 8..].copy_from_slice(&[1, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff]);
    bytes
}

/// A WebM initialization segment with one sound track, number 1, of milliseconds.
fn start(extra: &[u8]) -> Vec<u8> {
    let entry = cat(&[
        &element(0xD7, &[1]),
        &element(0x83, &[2]),
        &element(0x86, b"A_OPUS"),
        extra,
    ]);
    cat(&[
        &element(0x1A45_DFA3, &[]),
        &open(0x1853_8067),
        &element(0x1549_A966, &[]),
        &element(0x1654_AE6B, &element(0xAE, &entry)),
    ])
}

/// A `SimpleBlock` of track 1.
fn block(time: i16, flags: u8, data: &[u8]) -> Vec<u8> {
    element(0xA3, &cat(&[&[0x81], &time.to_be_bytes(), &[flags], data]))
}

fn cluster(blocks: &[u8]) -> Vec<u8> {
    element(0x1F43_B675, &cat(&[&element(0xE7, &[100]), blocks]))
}

const MS: i64 = 1_000_000;

fn webm(media: &[u8]) -> (Result<(), Error>, Vec<Segment>) {
    read(Container::WebM, &cat(&[&start(&[]), media]))
}

fn times(out: &[Segment]) -> Vec<(i64, i64, bool)> {
    frames(out)
        .iter()
        .map(|frame| (frame.presentation_time / MS, frame.duration / MS, frame.key))
        .collect()
}

#[test]
fn a_webm_block_lasts_until_the_next_one() {
    let blocks = cat(&[&block(0, 0x80, b"a"), &block(20, 0, b"b")]);
    let (result, out) = webm(&cluster(&blocks));
    assert_eq!(result, Ok(()));
    // The last one of the cluster lasts as long as the one before it.
    assert_eq!(times(&out), [(100, 20, true), (120, 20, false)]);
}

#[test]
fn a_webm_block_group_says_its_duration_and_whether_it_needs_another_frame() {
    let group = |extra: &[u8]| {
        let block = element(0xA1, &[0x81, 0, 0, 0, 7]);
        element(0xA0, &cat(&[&block, &element(0x9B, &[5]), extra]))
    };
    let blocks = cat(&[&group(&[]), &group(&element(0xFB, &[1]))]);
    assert_eq!(
        times(&webm(&cluster(&blocks)).1),
        [(100, 5, true), (100, 5, false)]
    );
}

#[test]
fn a_webm_cluster_of_unknown_length_ends_at_the_next_one() {
    let first = cat(&[
        &open(0x1F43_B675),
        &element(0xE7, &[100]),
        &block(0, 0x80, b"a"),
    ]);
    let mut reader = SegmentReader::new(Container::WebM);
    let mut out = Vec::new();
    reader
        .append(&cat(&[&start(&[]), &first]), &mut out)
        .unwrap();
    // It waits: the next block may tell how long it lasts.
    assert!(frames(&out).is_empty());
    reader.append(&cluster(&[]), &mut out).unwrap();
    assert_eq!(frames(&out).len(), 1);
}

#[test]
fn webm_lacing_is_taken_apart() {
    let lengths = |flags: u8, laced: &[u8]| -> Vec<usize> {
        let (result, mut out) = webm(&cluster(&block(0, flags, laced)));
        assert_eq!(result, Ok(()));
        out.retain(|segment| matches!(segment, Segment::Frame(_)));
        frames(&out).iter().map(|frame| frame.data.len()).collect()
    };
    // Xiph: 2 sizes of 256 (255 + 1) and 2 bytes, then the rest.
    let xiph = cat(&[&[2, 255, 1, 2], &[0; 256 + 2 + 3]]);
    assert_eq!(lengths(0x82, &xiph), [256, 2, 3]);
    // EBML: 5, then 2 less, then the rest.
    let ebml = cat(&[&[2, 0x85, 0x80 | 61], &[0; 5 + 3 + 4]]);
    assert_eq!(lengths(0x86, &ebml), [5, 3, 4]);
    assert_eq!(lengths(0x84, &[2, 1, 1, 2, 2, 3, 3]), [2, 2, 2]);
    for (flags, wrong) in [
        (0x82, &[1, 9, 0][..]),
        (0x86, &[2, 0x81, 0x80, 0]),
        (0x84, &[1, 0, 0, 0]),
    ] {
        assert_eq!(
            webm(&cluster(&block(0, flags, wrong))).0,
            Err(Error::Broken("the lacing of a WebM block is wrong"))
        );
    }
}

#[test]
fn webm_elements_are_limited_and_checked() {
    let big = |id: &[u8], size: usize| cat(&[id, &(size as u64 | 1 << 56).to_be_bytes()]);
    let too_large = Err(Error::TooLarge("a WebM element"));
    let (result, _) = read(
        Container::WebM,
        &big(&[0x16, 0x54, 0xAE, 0x6B], MAX_INIT_SEGMENT),
    );
    assert_eq!(result, too_large);
    let media = cat(&[&open(0x1F43_B675), &big(&[0xA3], MAX_MEDIA_SEGMENT)]);
    assert_eq!(webm(&media).0, too_large);
    let long = cat(&[&big(&[0x1F, 0x43, 0xB6, 0x75], 5), &block(0, 0x80, b"a")]);
    assert_eq!(
        webm(&long).0,
        Err(Error::Broken("a WebM element is longer than its cluster"))
    );
    assert_eq!(
        webm(&block(0, 0x80, b"a")).0,
        Err(Error::Broken("a WebM block outside a cluster"))
    );
}

#[test]
fn one_append_gives_a_limited_number_of_webm_frames() {
    // Fixed lacing: 256 frames of no bytes in each block.
    let blocks = block(0, 0x84, &[255]).repeat(MAX_FRAMES / 256 + 2);
    assert_eq!(
        webm(&cluster(&blocks)).0,
        Err(Error::TooLarge("the number of frames in one append"))
    );
}

#[test]
fn unknown_webm_elements_are_passed_over() {
    let unknown = element(0x1234_5678, b"unknown");
    let media = cat(&[
        &unknown,
        &cluster(&cat(&[&unknown, &block(0, 0x80, b"a")])),
        &unknown,
    ]);
    let (result, out) = webm(&media);
    assert_eq!(result, Ok(()));
    assert_eq!(frames(&out).len(), 1);
    // Not before the stream has begun: this is some other file.
    assert_eq!(
        read(Container::WebM, &unknown).0,
        Err(Error::Broken("an unknown WebM element"))
    );
}

#[test]
fn encoded_webm_tracks_are_not_read() {
    let (result, _) = read(Container::WebM, &start(&element(0x6D80, &[])));
    assert_eq!(
        result,
        Err(Error::Unsupported("compressed or encrypted frames"))
    );
}

fn buffer(media_type: &str) -> SegmentBuffer {
    SegmentBuffer::new(parse_type(media_type).unwrap())
}

fn append(buffer: &mut SegmentBuffer, bytes: &[u8]) -> Result<(), Error> {
    buffer.append(bytes, &mut Appended::default())
}

#[test]
fn a_type_names_a_container_and_codecs_that_go_in_it() {
    let sound = |container| MediaType {
        container,
        video: false,
    };
    assert_eq!(
        parse_type("audio/webm; codecs=\"opus\""),
        Some(sound(Container::WebM))
    );
    assert_eq!(
        parse_type("Audio/MP4;CODECS=mp4a.40.2"),
        Some(sound(Container::Mp4))
    );
    assert!(parse_type("video/mp4; codecs=\"avc1.42E01E, mp4a.40.2\"").is_some());
    for no in [
        "",
        "audio/webm",
        "audio/webm; codecs=\"\"",
        "audio/webm; codecs=\"mp4a.40.2\"",
        "audio/mp4; codecs=\"avc1.42E01E\"",
        "audio/ogg; codecs=\"opus\"",
        "text/mp4; codecs=\"opus\"",
        "video/webm; codecs=\"vp9, speex\"",
    ] {
        assert_eq!(parse_type(no), None, "{no}");
    }
}

#[test]
fn a_buffer_lists_the_frames_and_keeps_to_its_tracks() {
    let mut sound = buffer("audio/mp4; codecs=opus");
    let mut appended = Appended::default();
    sound.append(&moov(&["Opus"]), &mut appended).unwrap();
    assert_eq!(appended.first_init, Some(None));
    append(&mut sound, &fragment(0x02_0000, 0, &[3, 4], 7)).unwrap();
    assert_eq!(sound.frames().buffered(false), [(0.5, 0.54)]);

    // The same tracks again are no first segment, and the times go on in the same list.
    let mut appended = Appended::default();
    sound.append(&moov(&["Opus"]), &mut appended).unwrap();
    assert_eq!(appended.first_init, None);
    assert_eq!(sound.frames().len(), 2);

    let changed = Err(Error::Broken(
        "the tracks differ from the first initialization segment",
    ));
    assert_eq!(append(&mut sound, &moov(&["fLaC"])), changed);
    let not_allowed = Err(Error::Unsupported("a track that the type does not allow"));
    let mut other = buffer("audio/mp4; codecs=opus");
    assert_eq!(append(&mut other, &moov(&["zzzz"])), not_allowed);
}

#[test]
fn a_buffer_says_what_it_does_to_sound() {
    let mut sound = buffer("audio/mp4; codecs=opus");
    append(&mut sound, &moov(&["Opus"])).unwrap();
    assert!(matches!(sound.take_updates()[..], [Update::Sound(_)]));
    sound.set_timestamp_offset(1.);
    append(&mut sound, &fragment(0x02_0000, 0, &[3, 4], 7)).unwrap();
    let updates = sound.take_updates();
    let [
        Update::Frame {
            number: 0,
            time: first,
            data: ref bytes,
            ..
        },
        Update::Frame {
            number: 1,
            duration,
            ..
        },
    ] = updates[..]
    else {
        panic!("{updates:?}");
    };
    assert_eq!((first, duration, bytes.len()), (1.5, 0.02, 3));
    assert_eq!(sound.take_updates(), []);

    // The first time again: what goes is said before what comes.
    append(&mut sound, &fragment(0x02_0000, 0, &[5], 7)).unwrap();
    let updates = sound.take_updates();
    assert!(
        matches!(
            updates[..],
            [
                Update::Change(Change::Removed(0)),
                Update::Frame { number: 2, .. }
            ]
        ),
        "{updates:?}"
    );

    sound.remove(0., 10.);
    assert_eq!(
        sound.take_updates(),
        [
            // In the order of their times: frame 2 took the place of frame 0.
            Update::Change(Change::Removed(2)),
            Update::Change(Change::Removed(1))
        ]
    );
}

#[test]
fn an_abort_drops_what_has_not_arrived_whole() {
    let mut sound = buffer("audio/mp4; codecs=opus");
    append(&mut sound, &moov(&["Opus"])).unwrap();
    let whole = fragment(0x02_0000, 0, &[3], 7);
    append(&mut sound, &whole[..whole.len() - 1]).unwrap();
    assert_eq!(sound.bytes(), whole.len() - 1);
    sound.abort();
    assert_eq!(sound.bytes(), 0);
    append(&mut sound, &whole).unwrap();
    assert_eq!(sound.bytes(), 3);
}

#[test]
fn a_full_buffer_drops_what_was_played_and_then_says_no() {
    const SIZE: u32 = 4 * 1024 * 1024;
    let mut sound = buffer("audio/mp4; codecs=opus");
    append(&mut sound, &moov(&["Opus"])).unwrap();
    for second in 0..3 {
        sound.set_timestamp_offset(f64::from(second));
        append(&mut sound, &fragment(0x02_0000, 0, &[SIZE], SIZE as usize)).unwrap();
    }
    assert_eq!(sound.bytes(), MAX_SOUND_BYTES);
    // Nothing is before the start.
    assert!(!sound.make_room(0., 1));
    assert_eq!(sound.frames().len(), 3);
    assert!(sound.make_room(2.5, 1));
    assert_eq!(sound.frames().len(), 2);
    assert!(!sound.make_room(2.5, MAX_SOUND_BYTES + 1));
    assert!(buffer("video/mp4; codecs=opus").make_room(0., MAX_SOUND_BYTES + 1));
}

#[test]
fn ranges_of_two_buffers_are_cut_to_what_both_have() {
    let both = |a: &[(f64, f64)], b: &[(f64, f64)], ended| {
        buffered_by_all(vec![a.to_vec(), b.to_vec()], ended)
    };
    assert_eq!(
        both(&[(0., 4.), (6., 9.)], &[(1., 7.), (8., 10.)], false),
        [(1., 4.), (6., 7.), (8., 9.)]
    );
    // Once the stream has ended, the shorter buffer goes on as far as the longer one.
    let (sound, pictures) = ([(0., 2.023)], [(0., 1.), (1.5, 2.001)]);
    assert_eq!(both(&sound, &pictures, false), [(0., 1.), (1.5, 2.001)]);
    assert_eq!(both(&sound, &pictures, true), [(0., 1.), (1.5, 2.023)]);
    assert_eq!(both(&sound, &[], true), []);
    assert_eq!(buffered_by_all(Vec::new(), true), []);
}

#[test]
fn a_media_segment_lasts_until_its_data_has_come() {
    let mut sound = buffer("audio/mp4; codecs=opus");
    let init = moov(&["Opus"]);
    append(&mut sound, &init).unwrap();
    // A further initialization segment is none.
    append(&mut sound, &init[..12]).unwrap();
    assert!(!sound.in_media_segment());
    append(&mut sound, &init[12..]).unwrap();
    let whole = fragment(0x02_0000, 0, &[3], 7);
    append(&mut sound, &whole[..whole.len() - 1]).unwrap();
    assert!(sound.in_media_segment());
    append(&mut sound, &whole[whole.len() - 1..]).unwrap();
    assert!(!sound.in_media_segment());

    let in_segment = |media: &[u8]| {
        let mut reader = SegmentReader::new(Container::WebM);
        let bytes = cat(&[&start(&[]), media]);
        reader.append(&bytes, &mut Vec::new()).unwrap();
        reader.in_media_segment()
    };
    let whole = cluster(&block(0, 0x80, b"a"));
    assert!(!in_segment(&[]));
    assert!(in_segment(&whole[..whole.len() - 1]));
    assert!(!in_segment(&whole));
    assert!(in_segment(&cat(&[
        &open(0x1F43_B675),
        &element(0xE7, &[100]),
        &block(0, 0x80, b"a")
    ])));
}

#[test]
fn two_tracks_of_one_kind_keep_their_ids() {
    let tracks = |ids: [u32; 2]| {
        let mut body = Vec::new();
        let mut mvex = Vec::new();
        for (id, format) in ids.into_iter().zip(["Opus", "Opus"]) {
            body.extend(trak(id, format));
            mvex.extend(boxed("trex", &words(&[0, id, 1, 20, 0, 0])));
        }
        body.extend(boxed("mvex", &mvex));
        boxed("moov", &body)
    };
    let mut sound = buffer("audio/mp4; codecs=opus");
    append(&mut sound, &tracks([1, 2])).unwrap();
    append(&mut sound, &tracks([2, 1])).unwrap();
    assert_eq!(
        append(&mut sound, &tracks([1, 3])),
        Err(Error::Broken(
            "the tracks differ from the first initialization segment"
        ))
    );
}

#[test]
fn a_buffer_plays_one_track_of_sound() {
    let mut sound = buffer("audio/mp4; codecs=opus");
    append(&mut sound, &moov(&["Opus", "Opus"])).unwrap();
    sound.take_updates();
    append(&mut sound, &fragment_of(2, 0x02_0000, 0, &[3], 7)).unwrap();
    assert_eq!(sound.take_updates(), []);
    append(&mut sound, &fragment_of(1, 0x02_0000, 0, &[3], 7)).unwrap();
    assert!(matches!(sound.take_updates()[..], [Update::Frame { .. }]));
}

#[test]
fn opus_in_mp4_gives_the_head_that_webm_holds() {
    // Version 0, 2 channels, pre-skip 312, 48,000 Hz, gain -2, mapping family 0.
    let dops = boxed("dOps", &[0, 2, 1, 56, 0, 0, 0xbb, 0x80, 0xff, 0xfe, 0]);
    let mut body = trak_of(1, "Opus", &dops);
    body.extend(boxed("mvex", &boxed("trex", &words(&[0, 1, 1, 20, 0, 0]))));
    let (result, out) = read(Container::Mp4, &boxed("moov", &body));
    assert_eq!(result, Ok(()));
    let [Segment::Init(ref init)] = out[..] else {
        panic!("{out:?}");
    };
    assert_eq!(
        init.tracks[0].codec_data,
        b"OpusHead\x01\x02\x38\x01\x80\xbb\0\0\xfe\xff\0"
    );
}
