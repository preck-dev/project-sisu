// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The media backend that is written in Rust (`docs/design/media-rust.md`).
//!
//! It plays the sound of media elements: on the output device where the backend is made
//! [with it](RustBackend::with_device); into a pipe to the process that has the device where it
//! is [made with one](RustBackend::with_pipe); and else taken at the pace of one and dropped. With
//! the feature `media-video-in-page-process`, for development only, it shows AV1 pictures too.
//! Everything else (Web Audio, media streams, WebRTC) is as in the backend that decodes nothing.

#![forbid(unsafe_code)]

pub mod content;
pub mod device;
mod keyframe;
mod mp4;
pub mod output;
pub mod player;
pub mod reader;
pub mod sound;
pub mod source;
pub mod types;
#[cfg(feature = "media-video-in-page-process")]
mod video;
#[cfg(not(feature = "media-video-in-page-process"))]
#[path = "no_video.rs"]
mod video;

use std::collections::{HashMap, HashSet};
use std::io::PipeWriter;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use servo_base::generic_channel::GenericCallback;
use servo_media::{Backend, BackendInit, SupportsMediaType};
use servo_media_audio::context::{AudioContext, AudioContextOptions};
use servo_media_audio::sink::AudioSinkError;
use servo_media_dummy::DummyBackend;
use servo_media_player::context::PlayerGLContext;
use servo_media_player::video::VideoFrameRenderer;
use servo_media_player::{Player, PlayerEvent, StreamType, audio};
use servo_media_streams::capture::MediaTrackConstraintSet;
use servo_media_streams::device_monitor::MediaDeviceMonitor;
use servo_media_streams::registry::MediaStreamId;
use servo_media_streams::{MediaOutput, MediaSocket, MediaStreamType};
use servo_media_traits::ClientContextId;
use servo_media_webrtc::{WebRtcController, WebRtcSignaller};

use crate::output::Mixer;
use crate::player::{Control, Options, Output, Pace, RustPlayer};

/// The players by client context, and the contexts that are muted or suspended.
#[derive(Default)]
struct Contexts {
    players: HashMap<ClientContextId, Vec<Control>>,
    muted: HashSet<ClientContextId>,
    suspended: HashSet<ClientContextId>,
}

impl Contexts {
    fn tell(&mut self, context: &ClientContextId) {
        let muted = self.muted.contains(context);
        let suspended = self.suspended.contains(context);
        if let Some(players) = self.players.get_mut(context) {
            players.retain(|player| !player.is_gone());
            for player in players {
                player.set_context(muted, suspended);
            }
        }
    }
}

#[derive(Default)]
pub struct RustBackend {
    contexts: Mutex<Contexts>,
    /// `None`: this process has no way to a device.
    sound: Option<Arc<Mixer>>,
}

impl RustBackend {
    /// The backend of a process that may open the sound device: the only process of a browser
    /// that runs as one. **Never a content process**, which gets the backend of [`Self::init`]: a
    /// client of the sound server can do more than play.
    pub fn with_device() -> Self {
        Self::playing_into(Mixer::start(device::open))
    }

    /// The backend of a content process: its sound goes into `pipe`, and the process at the other
    /// end plays it.
    pub fn with_pipe(pipe: Arc<PipeWriter>) -> Self {
        Self::playing_into(Mixer::start(move || {
            content::PipeDevice::open(pipe.clone())
        }))
    }

    fn playing_into(mixer: std::io::Result<Arc<Mixer>>) -> Self {
        let sound = mixer
            .inspect_err(|error| log::warn!("No thread for the sound: {error}"))
            .ok();
        Self {
            sound,
            ..Default::default()
        }
    }

    fn contexts(&self) -> MutexGuard<'_, Contexts> {
        self.contexts.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl BackendInit for RustBackend {
    /// Without the sound device.
    fn init() -> Box<dyn Backend> {
        Box::new(RustBackend::default())
    }
}

impl Backend for RustBackend {
    fn create_player(
        &self,
        id: &ClientContextId,
        stream_type: StreamType,
        events: GenericCallback<PlayerEvent>,
        renderer: Option<Arc<Mutex<dyn VideoFrameRenderer>>>,
        // A media element that feeds a Web Audio graph comes with Web Audio's output.
        _: Option<Arc<Mutex<dyn audio::AudioRenderer>>>,
        _: Box<dyn PlayerGLContext>,
    ) -> Arc<Mutex<dyn Player>> {
        let output: Box<dyn Output> = match &self.sound {
            Some(mixer) => Box::new(mixer.stream()),
            None => Box::new(Pace::default()),
        };
        let player = RustPlayer::new(
            stream_type,
            events,
            output,
            Options {
                renderer,
                ..Default::default()
            },
        );
        let mut contexts = self.contexts();
        let players = contexts.players.entry(*id).or_default();
        players.retain(|player| !player.is_gone());
        players.push(player.control());
        contexts.tell(id);
        Arc::new(Mutex::new(player))
    }

    fn create_audiostream(&self) -> MediaStreamId {
        DummyBackend.create_audiostream()
    }

    fn create_videostream(&self) -> MediaStreamId {
        DummyBackend.create_videostream()
    }

    fn create_stream_output(&self) -> Box<dyn MediaOutput> {
        DummyBackend.create_stream_output()
    }

    fn create_stream_and_socket(
        &self,
        ty: MediaStreamType,
    ) -> (Box<dyn MediaSocket>, MediaStreamId) {
        DummyBackend.create_stream_and_socket(ty)
    }

    fn create_audioinput_stream(&self, set: MediaTrackConstraintSet) -> Option<MediaStreamId> {
        DummyBackend.create_audioinput_stream(set)
    }

    fn create_videoinput_stream(&self, set: MediaTrackConstraintSet) -> Option<MediaStreamId> {
        DummyBackend.create_videoinput_stream(set)
    }

    fn create_audio_context(
        &self,
        id: &ClientContextId,
        options: AudioContextOptions,
    ) -> Result<Arc<Mutex<AudioContext>>, AudioSinkError> {
        DummyBackend.create_audio_context(id, options)
    }

    fn create_webrtc(&self, signaller: Box<dyn WebRtcSignaller>) -> WebRtcController {
        DummyBackend.create_webrtc(signaller)
    }

    fn can_play_type(&self, media_type: &str) -> SupportsMediaType {
        types::can_play_type(media_type)
    }

    fn get_device_monitor(&self) -> Box<dyn MediaDeviceMonitor> {
        DummyBackend.get_device_monitor()
    }

    fn mute(&self, id: &ClientContextId, muted: bool) {
        let mut contexts = self.contexts();
        if muted {
            contexts.muted.insert(*id);
        } else {
            contexts.muted.remove(id);
        }
        contexts.tell(id);
    }

    fn suspend(&self, id: &ClientContextId) {
        let mut contexts = self.contexts();
        contexts.suspended.insert(*id);
        contexts.tell(id);
    }

    fn resume(&self, id: &ClientContextId) {
        let mut contexts = self.contexts();
        contexts.suspended.remove(id);
        contexts.tell(id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_backend_that_says_so_has_the_device() {
        assert!(RustBackend::default().sound.is_none());
        assert!(RustBackend::with_device().sound.is_some());
    }
}
