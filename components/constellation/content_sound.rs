// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The sound of content processes (`docs/design/media-rust.md`): each sends samples through a
//! pipe, and this, the first process, plays them. Who plays is the embedding engine's to say.

use std::io::{self, PipeWriter};
use std::sync::Arc;

use servo_base::id::{PipelineId, WebViewId};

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
    /// Applies a web view's mute where its pages are, and then to the pipes.
    pub(crate) fn mute_web_view_in_processes(&self, webview_id: WebViewId, muted: bool) {
        for pipeline in self.pipelines.values() {
            if pipeline.webview_id == webview_id {
                pipeline.send_media_muted(muted);
            }
        }
        self.mute_content_sound();
    }

    /// A page that has just been added: its process is told if its web view is muted, and a
    /// page that is not muted may have come into a process that was all muted.
    pub(crate) fn mute_new_page(&self, pipeline_id: PipelineId) {
        if let Some(pipeline) = self.pipelines.get(&pipeline_id) &&
            self.media_processes.is_muted(pipeline.webview_id)
        {
            pipeline.send_media_muted(true);
        }
        self.mute_content_sound();
    }

    /// The first process silences the pipe of a process all of whose web views are muted, and
    /// hears the others. A muted web view that shares its process with one that is not muted
    /// is silenced by the process itself ([`Constellation::mute_web_view_in_processes`]),
    /// which one that was taken over need not do.
    pub(crate) fn mute_content_sound(&self) {
        self.set_content_sound_mute(Some);
    }

    /// After a page or a web view has gone: a process may be left with muted web views only.
    /// Nothing becomes audible here.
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
                |webview| self.webviews.contains_key(&webview),
                |webview| self.media_processes.is_muted(webview),
            ))
        });
    }
}

/// Whether a process that has the pages of `web_views` is to be silent: one of them is of a
/// web view that is open, and each of those is muted. A closed web view has pages until they
/// have exited, and its mute is forgotten by then.
fn all_muted<T: Copy>(
    web_views: impl Iterator<Item = T>,
    is_open: impl Fn(T) -> bool,
    is_muted: impl Fn(T) -> bool,
) -> bool {
    let mut web_views = web_views.filter(|web_view| is_open(*web_view)).peekable();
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
        let open = |web_view| web_view != 20;
        let muted = |web_view| web_view < 10;
        assert!(all_muted([1, 2].into_iter(), open, muted));
        assert!(!all_muted([1, 12].into_iter(), open, muted));
        // 20 is closed, its pages have not exited.
        assert!(all_muted([1, 20].into_iter(), open, muted));
        assert!(!all_muted([20].into_iter(), open, muted));
        // A process that no page has come into yet.
        assert!(!all_muted(std::iter::empty(), open, muted));
    }
}
