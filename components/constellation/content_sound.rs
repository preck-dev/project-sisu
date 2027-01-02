// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The sound of content processes (`docs/design/media-rust.md`): each sends samples through a
//! pipe, and this, the first process, plays them. Who plays is the embedding engine's to say.

use std::io::{self, PipeWriter};
use std::sync::Arc;

use crate::constellation::Constellation;

/// The first process's end of one content process's sound. Dropping it ends the sound.
pub trait ContentSound: Send {
    /// Silences it here, whatever the process sends.
    fn set_muted(&self, muted: bool);
}

/// Makes the pipe of one content process: the end that the process writes, and what plays the
/// other.
pub type ContentSoundPipes =
    Arc<dyn Fn() -> io::Result<(PipeWriter, Box<dyn ContentSound>)> + Send + Sync>;

impl<STF, SWF> Constellation<STF, SWF> {
    /// The first process silences the pipe of a process all of whose web views are muted, and
    /// hears the others. Nothing else applies a web view's mute to this sound: the mute does not
    /// reach the content process, so a muted view that shares its process with one that is not
    /// muted is heard.
    pub(crate) fn mute_content_sound(&self) {
        self.set_content_sound_mute(Some);
    }

    /// After a page has gone: a process may be left with muted web views only. Nothing becomes
    /// audible here, because the mute of a web view that is being closed is forgotten while its
    /// pages still exist.
    pub(crate) fn silence_content_sound(&self) {
        self.set_content_sound_mute(only_silence);
    }

    /// `change`: from "every web view of the process is muted" to what its pipe is set to, if it
    /// is set.
    fn set_content_sound_mute(&self, change: fn(bool) -> Option<bool>) {
        if self.content_sound.is_none() {
            return;
        }
        self.process_manager.set_sound_muted(|event_loop| {
            change(all_muted(
                self.pipelines
                    .values()
                    .filter(|pipeline| pipeline.event_loop.id() == event_loop)
                    .map(|pipeline| pipeline.webview_id),
                |webview| self.media_processes.is_muted(webview),
            ))
        });
    }
}

/// Whether a process that has the pages of `web_views` is to be silent: it has one, and each
/// is muted.
fn all_muted<T>(web_views: impl Iterator<Item = T>, is_muted: impl Fn(T) -> bool) -> bool {
    let mut web_views = web_views.peekable();
    web_views.peek().is_some() && web_views.all(is_muted)
}

fn only_silence(all_muted: bool) -> Option<bool> {
    all_muted.then_some(true)
}

#[cfg(test)]
mod tests {
    use super::{all_muted, only_silence};

    #[test]
    fn a_page_that_goes_makes_nothing_audible() {
        assert_eq!(only_silence(true), Some(true));
        assert_eq!(only_silence(false), None);
    }

    #[test]
    fn a_process_is_silent_only_if_every_web_view_of_it_is_muted() {
        let muted = |web_view| web_view < 10;
        assert!(all_muted([1, 2].into_iter(), muted));
        assert!(!all_muted([1, 12].into_iter(), muted));
        // A process that no page has come into yet.
        assert!(!all_muted(std::iter::empty(), muted));
    }
}
