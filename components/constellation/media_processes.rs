// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The media processes of the content processes (issue #460,
//! `docs/design/process-broker/454-media-process.md`). The first process starts one when a content
//! process asks, gives the content process its ends of the channel, keeps neither, and ends the
//! media process when the content process reports it or is gone, or when it has more threads than
//! it may have. It reads nothing that a media process says: it sees that one has ended by the
//! process itself (a pidfd).

use std::collections::{HashMap, HashSet};
#[cfg(target_os = "linux")]
use std::os::fd::OwnedFd;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::{io, thread};

use crossbeam_channel::{Receiver, Sender, bounded, select, unbounded};
use ipc_channel::ipc::{self, IpcReceiver, IpcSender};
use log::warn;
use preck_broker::media::MEDIA_START_TIMEOUT;
use preck_broker::{LifelineTimes, ProcessRecord, wait_within_thread_limit};
use preck_media::{FromMedia, MediaProcessRequest, ToMedia, TypeTable};
use preck_process::{ChildKind, Confinement, EndWatch, Launcher, Lockdown};
use serde::{Deserialize, Serialize};
use servo_base::generic_channel::{GenericReceiver, GenericSender};
use servo_base::id::{BrowsingContextId, ScriptEventLoopId, WebViewId};
use servo_config::opts::{self, Opts};
use servo_config::prefs::{self, Preferences};

use crate::UnprivilegedContent;

/// What the first process made at its start, so that media processes can be started. Without it
/// no content process has a media process.
pub struct MediaProcessSetup {
    /// What `canPlayType` answers from, in every content process.
    pub types: TypeTable,
    /// The media library's registry. A media process reads it and never writes it.
    pub registry: PathBuf,
    /// Opens the device that the sound of a media process is played on.
    #[cfg(target_os = "linux")]
    pub sound_device: OpenSoundDevice,
}

/// Opens a sound device; an error if the computer has none.
#[cfg(target_os = "linux")]
pub type OpenSoundDevice =
    Arc<dyn Fn() -> Result<Box<dyn preck_media::sound::Device>, String> + Send + Sync>;

/// What a new content process is given, so that it can have a media process.
#[derive(Deserialize, Serialize)]
pub struct MediaProcessInfo {
    /// The process's own, checked channel to the first process (check 19).
    pub requests: GenericSender<MediaProcessRequest>,
    pub types: TypeTable,
}

/// What a media process runs with.
#[derive(Deserialize, Serialize)]
pub struct MediaProcessContent {
    pub opts: Opts,
    pub prefs: Box<Preferences>,
    pub from_content: IpcReceiver<ToMedia>,
    pub to_content: IpcSender<FromMedia>,
}

/// The media processes that run, and the web views that are muted.
#[derive(Default)]
pub(crate) struct MediaProcesses {
    /// By the event loop of the content process and the web view that each is for.
    running: HashMap<(ScriptEventLoopId, WebViewId), Running>,
    muted: HashSet<WebViewId>,
}

/// The web view that `page` names, if a content process holds it (`held`: the web views of its
/// pipelines) and it is open. A closed one has pipelines until they have exited.
pub(crate) fn web_view_of_page(
    page: preck_media::Page,
    mut held: impl Iterator<Item = WebViewId>,
    is_open: impl Fn(&WebViewId) -> bool,
) -> Option<WebViewId> {
    held.find(|webview| {
        let context = BrowsingContextId::from(*webview);
        (context.namespace_id.0, context.index.0.get()) == (page.0, page.1.get()) &&
            is_open(webview)
    })
}

/// Dropping this ends the media process.
struct Running {
    number: u64,
    /// Whether the first process discards its sound.
    muted: Arc<AtomicBool>,
    _end: Sender<()>,
}

impl MediaProcesses {
    /// Starts a media process on a thread of its own, which answers `reply`, waits for the
    /// process to end or for the entry to be dropped, and ends and collects it.
    pub(crate) fn start(
        &mut self,
        event_loop: ScriptEventLoopId,
        webview: WebViewId,
        number: u64,
        record: Arc<ProcessRecord>,
        setup: &MediaProcessSetup,
        reply: GenericSender<preck_media::MediaChannels>,
    ) {
        let registry = setup.registry.clone();
        let muted = Arc::new(AtomicBool::new(self.muted.contains(&webview)));
        let sound = SoundOfAProcess::new(setup, muted.clone());
        let (end, ended) = unbounded();
        self.running.insert(
            (event_loop, webview),
            Running {
                number,
                muted,
                _end: end,
            },
        );
        let failed_reply = reply.clone();
        let failed_record = record.clone();
        let spawned = thread::Builder::new()
            .name("MediaProcess".to_owned())
            .spawn(move || {
                // The end of a start that failed is recorded before it is answered: the content
                // process may ask again as soon as it has the answer.
                let failed = |reply: &GenericSender<preck_media::MediaChannels>| {
                    record.media_ended(number);
                    let _ = reply.send(None);
                };
                run(registry, sound, reply, ended, failed);
                record.media_ended(number);
            });
        if let Err(error) = spawned {
            warn!("No thread to start a media process with: {error}");
            failed_record.media_ended(number);
            let _ = failed_reply.send(None);
        }
    }

    /// Ends the media processes of a content process.
    pub(crate) fn end(&mut self, event_loop: ScriptEventLoopId) {
        self.running.retain(|(of, _), _| *of != event_loop);
    }

    /// Ends the media process of one page of a content process.
    pub(crate) fn end_page(&mut self, event_loop: ScriptEventLoopId, webview: WebViewId) {
        self.running.remove(&(event_loop, webview));
    }

    /// Ends the media process that its content process reports as lost.
    pub(crate) fn end_lost(&mut self, event_loop: ScriptEventLoopId, number: u64) {
        self.running
            .retain(|(of, _), running| *of != event_loop || running.number != number);
    }

    pub(crate) fn close_webview(&mut self, webview: WebViewId) {
        self.running.retain(|(_, of), _| *of != webview);
        self.muted.remove(&webview);
    }

    pub(crate) fn is_muted(&self, webview: WebViewId) -> bool {
        self.muted.contains(&webview)
    }

    pub(crate) fn set_muted(&mut self, webview: WebViewId, muted: bool) {
        if muted {
            self.muted.insert(webview);
        } else {
            self.muted.remove(&webview);
        }
        for ((_, of), running) in &self.running {
            if *of == webview {
                running.muted.store(muted, Ordering::Relaxed);
            }
        }
    }
}

/// What the sound of one media process is played with.
struct SoundOfAProcess {
    #[cfg(target_os = "linux")]
    device: OpenSoundDevice,
    #[cfg(target_os = "linux")]
    muted: Arc<AtomicBool>,
}

impl SoundOfAProcess {
    #[cfg_attr(not(target_os = "linux"), expect(unused_variables))]
    fn new(setup: &MediaProcessSetup, muted: Arc<AtomicBool>) -> SoundOfAProcess {
        SoundOfAProcess {
            #[cfg(target_os = "linux")]
            device: setup.sound_device.clone(),
            #[cfg(target_os = "linux")]
            muted,
        }
    }
}

fn run(
    registry: PathBuf,
    sound: SoundOfAProcess,
    reply: GenericSender<preck_media::MediaChannels>,
    ended: Receiver<()>,
    failed: impl Fn(&GenericSender<preck_media::MediaChannels>),
) {
    let channels = (|| {
        let (to_media, from_content) = ipc::channel::<ToMedia>().ok()?;
        let (to_content, from_media) = ipc::channel::<FromMedia>().ok()?;
        let content = MediaProcessContent {
            opts: opts::get().for_content_process(),
            prefs: Box::new(prefs::get().for_content_process()),
            from_content,
            to_content,
        };
        Some((to_media, from_media, content))
    })();
    let Some((to_media, from_media, content)) = channels else {
        warn!("No channels for a media process");
        failed(&reply);
        return;
    };

    // The pipe of the sound: the writing end is given to the media process alone (check 19).
    #[cfg(target_os = "linux")]
    let (lockdown, read_end) = match preck_media::sound::pipe() {
        Ok((read_end, write_end)) => (media_lockdown(registry, write_end), read_end),
        Err(error) => {
            warn!("No pipe for the sound of a media process: {error}");
            failed(&reply);
            return;
        },
    };
    #[cfg(not(target_os = "linux"))]
    let lockdown = media_lockdown(registry);
    // The launcher is dropped at the end of this statement, and with it the first process's copy
    // of the writing end: the pipe of a media process that kept the end to itself ends with it.
    let spawned = Launcher::new()
        .program(opts::get().content_process_program.clone())
        .lockdown(lockdown)
        .start_timeout(MEDIA_START_TIMEOUT)
        .spawn(
            ChildKind::Media,
            Confinement::LockedDown,
            UnprivilegedContent::Media(content),
        );
    let mut process = match spawned {
        Ok(process) => process,
        Err(error) => {
            warn!("{error}");
            failed(&reply);
            return;
        },
    };
    // Stopped when this function returns, by which time the process is killed. The end of the
    // pipe is not waited for: a process that was taken over can have passed the writing end on.
    #[cfg(target_os = "linux")]
    let Some(_playing) = play_the_sound(
        thread::Builder::new(),
        preck_media::sound::Reader::new(read_end).muted_by(sound.muted),
        sound.device,
        || {
            process.kill();
            failed(&reply);
        },
    ) else {
        return;
    };
    #[cfg(not(target_os = "linux"))]
    let SoundOfAProcess {} = sound;

    // Before anything can collect the process, so that the number is still its own.
    let gone = match process.end_watch().and_then(watch_on_own_thread) {
        Ok(gone) => gone,
        Err(error) => {
            warn!("Cannot watch a media process: {error}");
            process.kill();
            failed(&reply);
            return;
        },
    };
    // The content process's ends leave this process with the answer: it keeps neither.
    let channels = (to_media, GenericReceiver::from_ipc(from_media));
    if reply.send(Some(channels)).is_ok() {
        // A tick as the lifeline's of a content process, at which the threads are counted.
        let tick = LifelineTimes::default().tick;
        wait_within_thread_limit(&process, tick, |tick| {
            select! {
                recv(gone) -> _ => true,
                recv(ended) -> _ => true,
                default(tick) => false,
            }
        });
    }
    process.kill();
}

/// Plays what `reader` takes on a thread made by `thread`. Without that thread the clock of the
/// media process's players would have no pace, so the start has failed: `give_up` is called.
#[cfg(target_os = "linux")]
fn play_the_sound(
    thread: thread::Builder,
    reader: preck_media::sound::Reader,
    device: OpenSoundDevice,
    give_up: impl FnOnce(),
) -> Option<preck_media::sound::Playing> {
    match preck_media::sound::start(thread, reader, move || device()) {
        Ok(playing) => Some(playing),
        Err(error) => {
            warn!("No thread to play the sound of a media process with: {error}");
            give_up();
            None
        },
    }
}

/// What is returned closes when the media process has ended. A thread of its own waits for that.
fn watch_on_own_thread(end: EndWatch) -> io::Result<Receiver<()>> {
    let (watching, gone) = bounded::<()>(0);
    thread::Builder::new()
        .name("MediaEnd".to_owned())
        .spawn(move || {
            end.wait();
            drop(watching);
        })?;
    Ok(gone)
}

#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
fn media_lockdown(registry: PathBuf, sound: OwnedFd) -> Option<Arc<dyn Lockdown>> {
    Some(Arc::new(
        preck_process::MediaLockdown::new()
            .registry(registry)
            .sound(sound),
    ))
}

/// Only Linux has the lockdown of a media process; without it none is started.
#[cfg(all(
    target_os = "linux",
    not(any(target_arch = "x86_64", target_arch = "aarch64"))
))]
fn media_lockdown(_registry: PathBuf, _sound: OwnedFd) -> Option<Arc<dyn Lockdown>> {
    None
}

#[cfg(not(target_os = "linux"))]
fn media_lockdown(_registry: PathBuf) -> Option<Arc<dyn Lockdown>> {
    None
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use servo_base::generic_channel;
    use servo_base::id::{PipelineNamespace, PipelineNamespaceId};

    use super::*;

    /// A start that is read after its web view was closed names a page that pipelines still
    /// hold. No process is started for it: nothing would end it with the page.
    #[test]
    fn nothing_is_started_for_a_web_view_that_is_closed() {
        PipelineNamespace::install(PipelineNamespaceId(1));
        let webview = WebViewId::mock_for_testing(BrowsingContextId::new());
        let context = BrowsingContextId::from(webview);
        let page = (context.namespace_id.0, context.index.0);
        let held = || [webview].into_iter();
        assert_eq!(web_view_of_page(page, held(), |_| true), Some(webview));
        assert_eq!(web_view_of_page(page, held(), |_| false), None);
        // A page that the process does not hold.
        assert_eq!(web_view_of_page(page, [].into_iter(), |_| true), None);
    }

    /// A thread that cannot be started is a failed start, which the content process is answered
    /// with no channel for; its elements then get an error (`preck/media/tests/starting.rs`).
    #[test]
    fn a_sound_thread_that_cannot_be_started_ends_the_start() {
        let (read_end, _write_end) = preck_media::sound::pipe().expect("a pipe");
        let (reply, answer) =
            generic_channel::channel::<preck_media::MediaChannels>().expect("a channel");
        let device: OpenSoundDevice = Arc::new(|| Err("none".to_owned()));
        // No system has this much room for a stack.
        let playing = play_the_sound(
            thread::Builder::new().stack_size(1 << 60),
            preck_media::sound::Reader::new(read_end),
            device,
            || reply.send(None).expect("the answer"),
        );
        assert!(playing.is_none());
        assert!(matches!(answer.try_recv(), Ok(None)));
    }
}
