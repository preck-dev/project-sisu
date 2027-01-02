/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The list of a buffer's frames: what is replaced, removed, dropped and reported.

use servo_media_segments::{Error, Frame, FrameList, MAX_FRAMES};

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
    // A group that starts inside a frame takes its place, and what depended on it.
    list.add(&frame(1, 1.5, true)).unwrap();
    assert_eq!(list.buffered(false), [(0., 1.), (1.5, 2.5), (4., 5.)]);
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
