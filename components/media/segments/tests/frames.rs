/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The list of a buffer's frames: what is replaced, removed, dropped and reported.

use servo_media_segments::{Change, Error, Frame, FrameList, MAX_FRAMES};

/// A frame of one second, shown when it is decoded. One tick is one millisecond.
fn frame(track: u64, second: f64, key: bool) -> Frame {
    let time = (second * 1000.) as i64;
    Frame {
        track,
        presentation_time: time,
        decode_time: time,
        duration: 1000,
        key,
        data: vec![0; 10],
    }
}

/// One track with a key frame every `group` seconds.
fn pictures(seconds: std::ops::Range<u32>, group: u32) -> FrameList {
    let mut list = FrameList::new(&[(1, 1000)]);
    append(&mut list, seconds, group);
    list
}

fn append(list: &mut FrameList, seconds: std::ops::Range<u32>, group: u32) {
    for second in seconds {
        list.add(&frame(1, second.into(), second % group == 0))
            .unwrap();
    }
}

#[test]
fn test_buffered_ranges_and_the_highest_end() {
    let mut list = pictures(0..3, 1);
    append(&mut list, 5..7, 1);
    assert_eq!(list.buffered(false), [(0., 3.), (5., 7.)]);
    assert_eq!(list.highest_end(), 7.);
    assert_eq!((list.len(), list.bytes()), (5, 50));
}

#[test]
fn test_times_are_rounded_into_one_range() {
    let mut list = FrameList::new(&[(1, 3)]);
    for tick in 0..6 {
        let mut frame = frame(1, 0., true);
        (frame.presentation_time, frame.decode_time, frame.duration) = (tick, tick, 1);
        list.add(&frame).unwrap();
    }
    assert_eq!(list.buffered(false), [(0., 1.999999)]);
}

#[test]
fn test_a_group_must_start_with_a_key_frame() {
    let mut list = FrameList::new(&[(1, 1000)]);
    list.add(&frame(1, 0., false)).unwrap();
    assert!(list.is_empty());
    list.add(&frame(1, 1., true)).unwrap();
    list.add(&frame(1, 2., false)).unwrap();
    // A hole of more than two frames in decode time.
    list.add(&frame(1, 9., false)).unwrap();
    assert_eq!(list.buffered(false), [(1., 3.)]);
    // A step back.
    list.add(&frame(1, 9., true)).unwrap();
    list.add(&frame(1, 0., false)).unwrap();
    assert_eq!(list.buffered(false), [(1., 3.), (9., 10.)]);
}

#[test]
fn test_an_append_replaces_what_it_overlaps_and_what_depends_on_it() {
    let mut list = pictures(0..8, 4);
    // Over the key frame of the second group: the whole group goes.
    let mut new = frame(1, 4., true);
    new.data = vec![0; 1];
    list.add(&new).unwrap();
    assert_eq!(list.buffered(false), [(0., 5.)]);
    assert_eq!((list.len(), list.bytes()), (5, 41));
    // A group that starts inside a frame ends it there. What it overlaps goes.
    list.add(&frame(1, 1.5, true)).unwrap();
    assert_eq!(list.buffered(false), [(0., 2.5), (4., 5.)]);
    assert_eq!((list.len(), list.bytes()), (4, 31));
}

#[test]
fn test_a_group_that_starts_with_a_frame_takes_its_place() {
    // One tick is one microsecond.
    let mut first = frame(1, 0., true);
    first.duration = 1_000_000;
    for (start, held) in [(1, 1), (2, 2)] {
        let mut list = FrameList::new(&[(1, 1_000_000)]);
        list.add(&first).unwrap();
        list.reset();
        let mut next = first.clone();
        (next.presentation_time, next.decode_time) = (start, start);
        list.add(&next).unwrap();
        assert_eq!(list.len(), held, "a start after {start} microseconds");
    }
}

#[test]
fn test_what_depends_on_a_frame_is_in_its_own_group() {
    let mut list = FrameList::new(&[(1, 1000)]);
    let add = |list: &mut FrameList, shown: i64, decoded: i64, key| {
        let mut next = frame(1, 0., key);
        (next.presentation_time, next.decode_time) = (shown, decoded);
        list.add(&next).unwrap();
    };
    for (second, shown) in [0, 4, 1, 2, 3].into_iter().enumerate() {
        add(&mut list, shown * 1000, second as i64 * 1000, second == 0);
    }
    list.reset();
    // The new group mixes with the old one in decode time.
    add(&mut list, 2000, 500, true);
    add(&mut list, 3000, 1500, false);
    add(&mut list, 4000, 2500, false);
    assert_eq!(list.buffered(false), [(0., 1.), (2., 5.)]);
    assert_eq!(list.len(), 4);
}

#[test]
fn test_the_list_says_what_it_did_to_the_frames_it_held() {
    let mut list = FrameList::new(&[(1, 1000)]);
    for second in 0..4u32 {
        let number = list.add(&frame(1, second.into(), second == 0)).unwrap();
        assert_eq!(number, Some(second.into()));
    }
    assert_eq!(list.take_changes(), []);
    assert_eq!(list.add(&frame(1, 1.5, true)).unwrap(), Some(4));
    assert_eq!(
        list.take_changes(),
        [Change::Cut(1, 0.5), Change::Removed(2), Change::Removed(3)]
    );
    list.remove(0., 1.);
    assert_eq!(
        list.take_changes(),
        [Change::Removed(0), Change::Removed(1)]
    );
    // A frame that is passed over has no number.
    assert_eq!(list.add(&frame(2, 5., true)).unwrap(), None);
}

#[test]
fn test_remove_goes_on_to_the_next_key_frame() {
    let mut list = pictures(0..12, 4);
    list.remove(1., 2.);
    assert_eq!(list.buffered(false), [(0., 1.), (4., 12.)]);
    list.remove(8., f64::INFINITY);
    assert_eq!(list.buffered(false), [(0., 1.), (4., 8.)]);
    assert_eq!((list.len(), list.bytes()), (5, 50));
    // The group that was being appended is gone: a frame that needs it is passed over.
    list.add(&frame(1, 12., false)).unwrap();
    assert_eq!(list.len(), 5);
}

#[test]
fn test_remove_takes_the_rest_of_a_group_even_if_nothing_starts_in_the_range() {
    let mut list = pictures(0..8, 4);
    list.remove(0.5, 0.9);
    assert_eq!(list.buffered(false), [(0., 1.), (4., 8.)]);
}

#[test]
fn test_every_track_must_have_frames() {
    let mut list = FrameList::new(&[(1, 1000), (2, 1000)]);
    list.add(&frame(1, 0., true)).unwrap();
    assert_eq!(list.buffered(false), []);
    for second in 1..4 {
        list.add(&frame(1, second.into(), true)).unwrap();
    }
    list.add(&frame(2, 1., true)).unwrap();
    assert_eq!(list.buffered(false), [(1., 2.)]);
    assert_eq!(list.buffered(true), [(1., 4.)]);
    // A track that the initialization segment did not name.
    list.add(&frame(3, 20., true)).unwrap();
    assert_eq!(list.highest_end(), 4.);
}

#[test]
fn test_the_timestamp_offset_moves_what_is_appended() {
    let mut list = pictures(0..2, 1);
    list.set_timestamp_offset(10.);
    append(&mut list, 0..2, 1);
    assert_eq!(list.buffered(false), [(0., 2.), (10., 12.)]);
}

#[test]
fn test_eviction_takes_whole_groups_behind_the_position() {
    let mut list = pictures(0..12, 4);
    assert_eq!(list.evict(9., 1), 40);
    assert_eq!(list.buffered(false), [(4., 12.)]);
    // The group at the position stays, however much is wanted.
    assert_eq!(list.evict(9., 1000), 40);
    assert_eq!(list.buffered(false), [(8., 12.)]);
}

#[test]
fn test_eviction_keeps_what_both_tracks_need_at_the_position() {
    let mut list = FrameList::new(&[(1, 1000), (2, 1000)]);
    for second in 0..8u32 {
        list.add(&frame(1, second.into(), second % 4 == 0)).unwrap();
        list.add(&frame(2, second.into(), true)).unwrap();
    }
    // The pictures at 6 depend on the key frame at 4, so the sound from 4 stays too.
    assert_eq!(list.evict(6., 1000), 80);
    assert_eq!(list.buffered(false), [(4., 8.)]);
}

#[test]
fn test_a_list_holds_no_more_than_its_limit() {
    let mut list = FrameList::new(&[(1, 1000)]);
    let mut next = frame(1, 0., true);
    next.data = Vec::new();
    next.duration = 1;
    for time in 0..MAX_FRAMES as i64 {
        (next.presentation_time, next.decode_time) = (time, time);
        list.add(&next).unwrap();
    }
    (next.presentation_time, next.decode_time) = (MAX_FRAMES as i64, MAX_FRAMES as i64);
    assert!(matches!(list.add(&next), Err(Error::TooLarge(_))));
    assert_eq!(list.len(), MAX_FRAMES);
}

#[test]
fn test_a_frame_of_no_duration_keeps_what_depends_on_it() {
    let mut list = FrameList::new(&[(1, 1000)]);
    let mut key = frame(1, 0., true);
    key.duration = 0;
    list.add(&key).unwrap();
    list.add(&frame(1, 0., false)).unwrap();
    assert_eq!((list.len(), list.bytes()), (2, 20));
}

#[test]
fn test_new_tracks_go_on_in_the_list_of_the_old() {
    let mut list = pictures(0..2, 1);
    list.set_tracks(&[(7, 2000)]);
    let mut next = frame(7, 0., true);
    (next.presentation_time, next.decode_time, next.duration) = (4000, 4000, 2000);
    list.add(&next).unwrap();
    assert_eq!(list.buffered(false), [(0., 3.)]);
    assert_eq!(list.last_start(), 2.);
}
