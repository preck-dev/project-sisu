// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What stands in the place of `video.rs` without the feature `media-video-in-page-process`: no
//! track is shown, so no decoder is made (docs/design/media-rust.md, "The gate").

use std::sync::{Arc, Mutex};

use servo_media_player::video::VideoFrameRenderer;
use symphonia::core::formats::Track;

use crate::player::Shared;

/// The video track that is shown. There is none in this build.
#[allow(dead_code)]
pub struct VideoTrack {
    pub id: u32,
    pub width: u32,
    pub height: u32,
    pub length: Option<f64>,
}

pub fn track(_: &[Track]) -> Option<VideoTrack> {
    None
}

#[derive(Default)]
pub struct VideoQueue {}

impl VideoQueue {
    pub fn push(&mut self, _: f64, _: bool, _: &[u8], _: f64) {}

    pub fn clear(&mut self) {}

    pub fn set_off(&mut self, _: bool) {}

    pub fn held(&self) -> usize {
        0
    }

    pub fn holds_reader(&self, _: bool) -> bool {
        false
    }
}

pub fn spawn(_: Arc<Shared>, _: Arc<Mutex<dyn VideoFrameRenderer>>) -> Result<(), String> {
    Ok(())
}
