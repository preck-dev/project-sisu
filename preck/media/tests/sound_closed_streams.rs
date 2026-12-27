// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The pipe of the sound in a process whose standard streams are closed (issue #1336). The test
//! has this program to itself: it closes descriptors that another test could be given.

#![cfg(target_os = "linux")]
#![expect(unsafe_code)]

use std::os::fd::AsRawFd;

use preck_media::sound::pipe;

/// The child that is started with the writing end has its own streams put on 0, 1 and 2: an end
/// with one of those numbers would be replaced, and the media process would have no sound.
#[test]
fn a_pipe_is_never_one_of_the_standard_streams() {
    for closed in [&[0][..], &[1], &[2], &[0, 1], &[0, 1, 2]] {
        // SAFETY: these calls take numbers only; what is closed is put back below.
        let saved: Vec<_> = closed
            .iter()
            .map(|&stream| unsafe {
                let saved = libc::fcntl(stream, libc::F_DUPFD_CLOEXEC, 100);
                libc::close(stream);
                (stream, saved)
            })
            .collect();
        let made = pipe().map(|(read, write)| (read.as_raw_fd(), write.as_raw_fd()));
        for (stream, saved) in saved {
            // SAFETY: as above.
            unsafe {
                libc::dup2(saved, stream);
                libc::close(saved);
            }
        }
        let (read, write) = made.expect("a pipe");
        assert!(
            read > 2 && write > 2,
            "{closed:?} closed: {read} and {write}"
        );
    }
}
