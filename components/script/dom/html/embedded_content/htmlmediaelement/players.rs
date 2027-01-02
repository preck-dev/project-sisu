// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Which media elements hold a player (issues #661 and #797).
//!
//! When every place is taken (see `media_player_slot.rs`), a player is taken back from an element
//! that does not play. The element is *suspended*: its position, volume, speed, ranges and last
//! picture stay, the page is told nothing, and a new player is made when the element needs one.
//! An element with `preload="none"`, and one that nobody has started and that is out of view,
//! keep no player at all.

use std::cell::Cell;

use js::context::JSContext;
use net_traits::blob_url_store::UrlWithBlobClaim;
use script_bindings::cell::DomRefCell;
use servo_url::ServoUrl;

use super::*;
use crate::event_loop::script_thread::ScriptThread;

thread_local! {
    /// Counts the uses of media elements, to tell which was used longest ago.
    static USES: Cell<u64> = const { Cell::new(0) };
}

/// What an element has in place of a player that works.
#[derive(Clone, Copy, Default, MallocSizeOf, PartialEq)]
pub(super) enum PlayerState {
    /// Nothing special: the element has a player, or needs none.
    #[default]
    Normal,
    /// `preload="none"`: nothing is fetched until the element is told to play.
    NotFetched,
    /// Loading, and waiting for a place.
    Waiting,
    /// The player was given back. Everything the page can see of it was kept.
    Suspended,
    /// A new player is catching up with a suspended element.
    Resuming,
}

/// The part of a media element that is about its player.
#[derive(Default, JSTraceable, MallocSizeOf)]
pub(super) struct PlayerUse {
    /// The place of the player among those that the script thread may hold. It stays while
    /// `<source>` children are tried one after another.
    #[no_trace]
    slot: DomRefCell<Option<MediaPlayerSlot>>,
    #[no_trace]
    pub(super) state: Cell<PlayerState>,
    /// What to fetch in [`PlayerState::NotFetched`] and [`PlayerState::Waiting`].
    #[no_trace]
    pending: DomRefCell<Option<Resource>>,
    /// A suspended element that needs a player and waits for a place.
    wants_player: Cell<bool>,
    /// The new player of a resuming element was told where to go on.
    pub(super) resume_seek_sent: Cell<bool>,
    /// The player stopped at the end of the resource and is back at its start.
    pub(super) stopped_at_start: Cell<bool>,
    /// Fetching again for a resumed element: the page saw this fetch end already.
    pub(super) quiet_fetch: Cell<bool>,
    /// The buffered and seekable ranges of the player that was given back.
    ranges: DomRefCell<Option<(TimeRangesContainer, TimeRangesContainer)>>,
    /// Holds the blob behind a `blob:` address, which can then be asked for again although the
    /// page gives the address up.
    #[no_trace]
    blob: DomRefCell<Option<(ServoUrl, UrlWithBlobClaim)>>,
    /// The element was seen in view while it waited for a player.
    waits_in_view: Cell<bool>,
    /// The element was told to play or to seek since it last loaded.
    pub(super) started: Cell<bool>,
    last_used: Cell<u64>,
    /// The element is in the script thread's list.
    listed: Cell<bool>,
}

/// The answer to the request for a place.
#[derive(PartialEq)]
pub(super) enum Place {
    Taken,
    /// There is none, and there will be one, or nobody needs it yet.
    Wait,
    /// Every player is in use.
    Refused,
}

/// How readily a player is taken back; the lower, the sooner.
#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
enum Readiness {
    HiddenAndPaused,
    /// Still loading what nobody has asked to see.
    HiddenAndLoading,
    PausedInView,
}

/// What an element that changed tells its player.
#[derive(Debug, Eq, PartialEq)]
pub enum PlayerOrder {
    Nothing,
    Play,
    Pause,
}

/// A new player that is still catching up must not sound from the start of the resource: it is
/// told to play when it has its position.
pub fn player_order(catching_up: bool, is_playing: bool, potentially_playing: bool) -> PlayerOrder {
    match (is_playing, potentially_playing) {
        _ if catching_up => PlayerOrder::Nothing,
        (false, true) => PlayerOrder::Play,
        (true, false) => PlayerOrder::Pause,
        (true, true) | (false, false) => PlayerOrder::Nothing,
    }
}

/// The picture while a new player catches up: the one that is shown stays, and the latest that
/// comes is held back.
#[derive(MallocSizeOf)]
pub struct HeldPicture<T> {
    frozen: bool,
    pending: Option<T>,
    /// The new player's picture from before it was told to seek.
    first: Option<T>,
}

// Not derived: that would ask a picture to have a default too.
impl<T> Default for HeldPicture<T> {
    fn default() -> Self {
        Self {
            frozen: false,
            pending: None,
            first: None,
        }
    }
}

impl<T> HeldPicture<T> {
    pub fn freeze(&mut self) {
        self.frozen = true;
    }

    /// The picture to show now, if it is not held back.
    pub fn offer(&mut self, picture: T) -> Option<T> {
        if self.frozen {
            self.pending = Some(picture);
            return None;
        }
        Some(picture)
    }

    /// The player is told to seek: what it showed before must not be seen.
    pub fn set_aside_pending(&mut self) {
        self.first = self.pending.take();
    }

    /// The seek cannot be done. The new player plays from its start, and its first picture is
    /// the one to show: it may draw no other one before it is at its end.
    pub fn take_back_set_aside(&mut self) {
        let first = self.first.take();
        self.pending = self.pending.take().or(first);
    }

    /// The picture that was held back, to be shown now.
    pub fn thaw(&mut self) -> Option<T> {
        self.frozen = false;
        self.first = None;
        self.pending.take()
    }
}

/// Where an element is that has ended: at its duration, if it has one. `last_told` is what the
/// media engine said last.
pub fn position_when_ended(last_told: f64, duration: f64) -> f64 {
    if duration.is_finite() {
        duration
    } else {
        last_told
    }
}

/// Whether a seek is done without asking the player. One that stopped at its end is at the start
/// already and answers no seek there. A looping element plays on, so its player is told to seek:
/// nothing else would start it again.
pub fn seek_is_done_without_player(stopped_at_start: bool, to_start: bool, looping: bool) -> bool {
    stopped_at_start && to_start && !looping
}

impl HTMLMediaElement {
    pub(super) fn player_kind(&self) -> MediaPlayerKind {
        match self.media_type_id() {
            HTMLMediaElementTypeId::HTMLAudioElement => MediaPlayerKind::Audio,
            HTMLMediaElementTypeId::HTMLVideoElement => MediaPlayerKind::Video,
        }
    }

    pub(super) fn note_use(&self) {
        let next = USES.get() + 1;
        USES.set(next);
        self.player_use.last_used.set(next);
    }

    fn list(&self) {
        if !self.player_use.listed.replace(true) {
            ScriptThread::add_media_element(self);
        }
    }

    /// Whether any part of the element is in the view of its window.
    fn in_view(&self, cx: &mut JSContext) -> bool {
        if !self.upcast::<Node>().is_connected() {
            return false;
        }
        let Some(area) = self.upcast::<Node>().border_box(cx) else {
            return false;
        };
        let view = self.owner_window().viewport_details().size;
        !area.is_empty() &&
            area.max_x().to_f32_px() > 0. &&
            area.max_y().to_f32_px() > 0. &&
            area.min_x().to_f32_px() < view.width &&
            area.min_y().to_f32_px() < view.height
    }

    /// Nobody has asked this element to play, and it will not start by itself.
    fn is_unstarted(&self) -> bool {
        self.Paused() && !self.player_use.started.get() && !self.eligible_for_autoplay()
    }

    /// Takes a place for a player, if the element does not hold one already. When every place is
    /// taken, a player that is not in use is taken back; then the garbage is collected, because
    /// elements that the page has dropped still hold their players until then.
    pub(super) fn take_place(&self, cx: &mut JSContext, asked_to_play: bool, woken: bool) -> Place {
        if self.player_use.slot.borrow().is_some() {
            return Place::Taken;
        }
        self.list();
        let kind = self.player_kind();
        let background = !asked_to_play && self.is_background(cx);
        let slot = MediaPlayerSlot::take(kind)
            .or_else(|| {
                self.take_back_a_player(cx, kind, background);
                MediaPlayerSlot::take(kind)
            })
            .or_else(|| {
                // A full collection is slow, and many may wait at once: none for what nobody
                // waits to see, and none for one that is only asked again.
                if background || woken {
                    return None;
                }
                self.owner_window().gc(cx);
                MediaPlayerSlot::take(kind)
            })
            .or_else(|| self.take_media_player_slot_for_a_person(kind, asked_to_play));
        match slot {
            Some(slot) => {
                *self.player_use.slot.borrow_mut() = Some(slot);
                self.refused_a_player.set(false);
                self.note_use();
                Place::Taken
            },
            None if background || self.a_place_will_be_free(kind) => Place::Wait,
            None => Place::Refused,
        }
    }

    /// Loads or waits without anybody waiting to see it.
    fn is_background(&self, cx: &mut JSContext) -> bool {
        self.is_unstarted() && !self.in_view(cx)
    }

    /// What a person asks to play is played, however many players are held. One click gives one
    /// such player: the activation is used up, so a script cannot take more with it.
    fn take_media_player_slot_for_a_person(
        &self,
        kind: MediaPlayerKind,
        asked_to_play: bool,
    ) -> Option<MediaPlayerSlot> {
        let window = self.owner_window();
        if (self.Paused() && !asked_to_play) || !window.has_transient_activation() {
            return None;
        }
        window.consume_user_activation();
        Some(MediaPlayerSlot::take_beyond_the_limit(kind))
    }

    /// The other elements of the kind that hold a player.
    fn other_holders(&self, kind: MediaPlayerKind) -> Vec<DomRoot<HTMLMediaElement>> {
        let mut elements = ScriptThread::media_elements();
        elements.retain(|element| {
            !std::ptr::eq(&**element, self) &&
                element.player_kind() == kind &&
                element.player_use.slot.borrow().is_some()
        });
        elements
    }

    /// Whether a holder is still loading or seeking what it does not play: it can give its player
    /// up when that is done.
    fn a_place_will_be_free(&self, kind: MediaPlayerKind) -> bool {
        self.other_holders(kind).iter().any(|element| {
            element.Paused() &&
                !element.in_error_state() &&
                // Not one of a `MediaSource`: see `can_be_suspended_after_a_seek`.
                element.media_source.get().is_none() &&
                (element.ready_state.get() < ReadyState::HaveCurrentData ||
                    element.player_use.state.get() == PlayerState::Resuming ||
                    element.seeking.get() && element.can_be_suspended_after_a_seek())
        })
    }

    fn take_back_a_player(&self, cx: &mut JSContext, kind: MediaPlayerKind, background: bool) {
        let mut candidates = Vec::new();
        for element in self.other_holders(kind) {
            let readiness = if element.can_be_suspended() {
                if element.in_view(cx) {
                    Readiness::PausedInView
                } else {
                    Readiness::HiddenAndPaused
                }
            } else if element.can_be_postponed() && !element.in_view(cx) {
                Readiness::HiddenAndLoading
            } else {
                continue;
            };
            // What loads out of view takes only from what has loaded and is out of view.
            if background && readiness != Readiness::HiddenAndPaused {
                continue;
            }
            candidates.push((readiness, element.player_use.last_used.get(), element));
        }
        candidates.sort_by_key(|(readiness, last_used, _)| (*readiness, *last_used));
        for (readiness, _, element) in candidates {
            if readiness == Readiness::HiddenAndLoading {
                element.postpone();
                return;
            }
            // The address may be given up already, and then the next one is asked.
            if element.hold_the_resource() {
                element.suspend(cx);
                return;
            }
        }
    }

    /// Whether everything that the page can see of the player can be kept and made again.
    fn can_be_suspended(&self) -> bool {
        !self.seeking.get() && self.can_be_suspended_after_a_seek()
    }

    /// The same without regard to a seek that is under way.
    fn can_be_suspended_after_a_seek(&self) -> bool {
        if self.player_use.state.get() != PlayerState::Normal ||
            self.player.borrow().is_none() ||
            // Its player holds the frames, which nothing can give again.
            self.media_source.get().is_some() ||
            !(self.Paused() || self.Ended()) ||
            self.in_error_state() ||
            self.ready_state.get() < ReadyState::HaveCurrentData ||
            self.eligible_for_autoplay() ||
            !self.pending_play_promises.borrow().is_empty()
        {
            return false;
        }
        // A stream and the graph of an `AudioContext` cannot be asked again.
        if self.audio_renderer.borrow().is_some() ||
            matches!(*self.src_object.borrow(), Some(SrcObject::MediaStream(_)))
        {
            return false;
        }
        // Without ranges the new player could not go on where the old one was. One that has
        // ended need not go on: playing it again starts at the beginning (issue #1660).
        if self.current_playback_position.get() != 0. &&
            !self.Ended() &&
            (!self
                .current_fetch_context
                .borrow()
                .as_ref()
                .is_some_and(|context| context.is_seekable()) ||
                self.seekable().is_empty())
        {
            return false;
        }
        // A picture that is a texture of the player would go with the player.
        let has_picture = self
            .video_tracks_list
            .get()
            .is_some_and(|tracks| tracks.selected_index().is_some());
        !(self.downcast::<HTMLVideoElement>().is_some() &&
            has_picture &&
            !self.video_renderer.lock().unwrap().has_picture_to_keep())
    }

    /// Whether the load can be put off and started again without the page seeing it.
    fn can_be_postponed(&self) -> bool {
        self.player_use.state.get() == PlayerState::Normal &&
            self.player.borrow().is_some() &&
            self.is_unstarted() &&
            !self.in_error_state() &&
            self.ready_state.get() == ReadyState::HaveNothing &&
            self.audio_renderer.borrow().is_none() &&
            self.src_object.borrow().is_none() &&
            self.resource_url.borrow().is_some()
    }

    /// The URL that the element's resource is fetched from.
    fn fetched_url(&self) -> Option<ServoUrl> {
        self.resource_url
            .borrow()
            .clone()
            .or_else(|| self.blob_url.borrow().clone())
    }

    /// Makes sure that the resource can be asked for again: `false` if it cannot.
    fn hold_the_resource(&self) -> bool {
        let Some(url) = self.fetched_url() else {
            return false;
        };
        let held = matches!(*self.player_use.blob.borrow(), Some((ref held, _)) if *held == url);
        if url.scheme() != "blob" || held {
            return true;
        }
        let claim = ensure_blob_referenced_by_url_is_kept_alive(&self.global(), url.clone());
        if claim.token().is_none() {
            return false;
        }
        *self.player_use.blob.borrow_mut() = Some((url, claim));
        true
    }

    /// A claim for one fetch of a held blob. Each has a token of its own, because the token of a
    /// fetch is used up with it: the held one must stay good for the next.
    pub(super) fn blob_claim(&self, url: &ServoUrl) -> Option<UrlWithBlobClaim> {
        self.player_use
            .blob
            .borrow()
            .as_ref()
            .filter(|(held, _)| held == url)
            .map(|(_, claim)| claim.clone().into_transfer().into_url())
    }

    fn give_the_place_back(&self) {
        *self.player_use.slot.borrow_mut() = None;
    }

    fn cancel_fetch(&self) {
        if let Some(ref mut context) = *self.current_fetch_context.borrow_mut() {
            context.cancel(CancelReason::Abort);
        }
        *self.current_fetch_context.borrow_mut() = None;
    }

    fn suspend(&self, cx: &mut JSContext) {
        debug!("A media element gives its player back");
        let ranges = (self.buffered_ranges(), self.seekable());
        *self.player_use.ranges.borrow_mut() = Some(ranges);
        self.cancel_fetch();
        self.stop_player();
        self.video_renderer.lock().unwrap().detach();
        self.give_the_place_back();
        self.player_use.stopped_at_start.set(false);
        self.player_use.state.set(PlayerState::Suspended);
        self.upcast::<Node>().dirty(cx.no_gc(), NodeDamage::Other);
    }

    /// Stops a load that nobody waits to see, until there is a place again.
    fn postpone(&self) {
        self.cancel_fetch();
        self.stop_player();
        self.video_renderer.lock().unwrap().reset();
        self.give_the_place_back();
        *self.player_use.pending.borrow_mut() =
            self.resource_url.borrow_mut().take().map(Resource::Url);
        self.player_use.state.set(PlayerState::Waiting);
    }

    /// Keeps what is to be fetched for later.
    pub(super) fn put_off(&self, resource: Resource, state: PlayerState) {
        self.list();
        self.note_use();
        *self.player_use.pending.borrow_mut() = Some(resource);
        self.player_use.state.set(state);
    }

    /// Forgets the player and everything that was kept of one. The load algorithm and errors.
    pub(super) fn forget_player_use(&self) {
        let held = self.player_use.slot.borrow().is_some();
        self.give_the_place_back();
        self.player_use.state.set(PlayerState::Normal);
        self.player_use.wants_player.set(false);
        self.player_use.stopped_at_start.set(false);
        *self.player_use.pending.borrow_mut() = None;
        *self.player_use.ranges.borrow_mut() = None;
        if held {
            self.wake_waiting_elements();
        }
    }

    /// The same for what belongs to the resource.
    pub(super) fn forget_resource_use(&self) {
        self.player_use.started.set(false);
        self.player_use.quiet_fetch.set(false);
        *self.player_use.blob.borrow_mut() = None;
    }

    pub(super) fn kept_ranges(&self) -> Option<(TimeRangesContainer, TimeRangesContainer)> {
        self.player_use.ranges.borrow().clone()
    }

    /// Gives the element the player that it needs now. `false` when every player is in use.
    pub(super) fn need_player(&self, cx: &mut JSContext, asked_to_play: bool, woken: bool) -> bool {
        let state = self.player_use.state.get();
        if matches!(state, PlayerState::Normal | PlayerState::Resuming) {
            self.note_use();
            return true;
        }
        match self.take_place(cx, asked_to_play, woken) {
            Place::Taken => {},
            Place::Wait => {
                if state == PlayerState::NotFetched {
                    self.player_use.state.set(PlayerState::Waiting);
                    self.network_state.set(NetworkState::Loading);
                } else if state == PlayerState::Suspended {
                    self.player_use.wants_player.set(true);
                }
                return true;
            },
            Place::Refused => return false,
        }
        self.player_use.wants_player.set(false);
        if state == PlayerState::Suspended {
            self.resume(cx);
        } else {
            let Some(resource) = self.player_use.pending.borrow_mut().take() else {
                return true;
            };
            self.player_use.state.set(PlayerState::Normal);
            self.network_state.set(NetworkState::Loading);
            self.load_with_player(cx, resource);
        }
        true
    }

    fn resume(&self, cx: &mut JSContext) {
        debug!("A media element takes a player again");
        self.player_use.state.set(PlayerState::Resuming);
        self.player_use.resume_seek_sent.set(false);
        self.player_use.quiet_fetch.set(true);
        self.video_renderer.lock().unwrap().freeze();
        let Some(url) = self.fetched_url() else {
            return;
        };
        if self.create_media_player(StreamType::Seekable).is_err() {
            self.media_data_processing_fatal_steps(cx, MEDIA_ERR_NETWORK);
            return;
        }
        self.fetch_request(cx, None, None);
    }

    /// Goes back to the start of a resource in which nothing can be sought, to play it again
    /// (issue #1745): a new player is made, which fetches it anew. `false` if the player can be
    /// told to seek instead, or if a new one could not have the resource.
    pub(super) fn start_again_without_a_seek(&self, cx: &mut JSContext) -> bool {
        if !self.seekable().is_empty() ||
            self.audio_renderer.borrow().is_some() ||
            matches!(*self.src_object.borrow(), Some(SrcObject::MediaStream(_))) ||
            !self.hold_the_resource()
        {
            return false;
        }
        self.current_playback_position.set(0.);
        self.official_playback_position.set(0.);
        // One that has given its player back, or whose new one is not there yet, goes on from
        // this position by itself.
        if self.player_use.state.get() == PlayerState::Normal {
            self.suspend(cx);
            if !self.need_player(cx, true, false) {
                // There is none to be had: it waits for one.
                self.player_use.wants_player.set(true);
            }
        }
        true
    }

    /// The new player of a resuming element knows the resource: tell it where to go on.
    pub(super) fn resume_at_position(&self, cx: &mut JSContext, duration: Option<Duration>) {
        if self.player_use.resume_seek_sent.get() {
            return;
        }
        let position = self.current_playback_position.get();
        // The file may have changed while the element had no player. The metadata has the new
        // length then, and no event for it need follow.
        if let Some(length) = duration {
            if length.as_secs_f64() < position {
                self.resume_shorter(cx, duration);
                return;
            }
            self.playback_duration_changed(duration);
        }
        if !self.seeking.get() && position == 0. {
            self.finish_resume(cx);
            // One that starts again after its end has only the data of that place, and nothing
            // else would say that there is more.
            if !self.Paused() && self.ready_state.get() == ReadyState::HaveCurrentData {
                self.change_ready_state(cx, ReadyState::HaveEnoughData);
            }
            return;
        }
        self.player_use.resume_seek_sent.set(true);
        // A picture from before the seek must not be shown.
        self.video_renderer
            .lock()
            .unwrap()
            .set_aside_pending_picture();
        // In a statement of its own: `finish_resume` locks the player again.
        let sought = self
            .player
            .borrow()
            .as_ref()
            .map(|player| player.lock().unwrap().seek(position));
        if let Some(Err(error)) = sought {
            error!("Could not seek player: {error:?}");
            // The file may have got shorter. A seek that the page asked for ends all the same.
            self.playback_seek_done(cx, self.current_seek_position.get());
            self.video_renderer
                .lock()
                .unwrap()
                .take_back_set_aside_picture();
            self.finish_resume(cx);
        }
    }

    pub(super) fn resume_seek_done(&self, cx: &mut JSContext, position: f64) {
        if !self.player_use.resume_seek_sent.get() {
            return;
        }
        if self.seeking.get() {
            // The page asked for this seek, and is told that it is done.
            if (position - self.current_seek_position.get()).abs() > SEEK_POSITION_THRESHOLD {
                return;
            }
            self.playback_seek_done(cx, position);
        }
        self.finish_resume(cx);
    }

    /// A new player may learn the length of the file, or a better one, only after its metadata.
    pub(super) fn resume_duration_changed(&self, cx: &mut JSContext, duration: Option<Duration>) {
        let Some(length) = duration.map(|duration| duration.as_secs_f64()) else {
            return;
        };
        let position = self.current_playback_position.get();
        if length >= position {
            self.playback_duration_changed(duration);
        } else if self.player_use.resume_seek_sent.get() {
            // The player was told to go to a place that the file does not have: its answer is
            // for another one, and nothing else would end the page's seek.
            self.resume_shorter(cx, duration);
        }
    }

    /// Ends the resume of an element whose file is now shorter than where the element was.
    fn resume_shorter(&self, cx: &mut JSContext, duration: Option<Duration>) {
        self.video_renderer
            .lock()
            .unwrap()
            .take_back_set_aside_picture();
        // Go on first, while the element still has the old length: one that is not paused plays,
        // as when the new player knows the length at once. From the new end it would not be
        // started, and would never be told that it got there.
        self.finish_resume(cx);
        // This seeks to the new end, as for any element whose resource got shorter.
        self.playback_duration_changed(duration);
        self.playback_seek_done(cx, self.current_seek_position.get());
    }

    fn finish_resume(&self, cx: &mut JSContext) {
        self.player_use.state.set(PlayerState::Normal);
        *self.player_use.ranges.borrow_mut() = None;
        self.video_renderer.lock().unwrap().thaw();
        if let Some(ref player) = *self.player.borrow() {
            let player = player.lock().unwrap();
            // The page may have switched the sound off by its track.
            if self
                .audio_tracks_list
                .get()
                .is_some_and(|tracks| tracks.len() > 0 && tracks.enabled_index().is_none()) &&
                let Err(error) = player.set_audio_track(0, false)
            {
                warn!("Could not set the audio track: {error:?}");
            }
            if !self.Paused() && !self.ended_playback(LoopCondition::Included) {
                if let Err(error) = player.set_playback_rate(self.playback_rate.get()) {
                    warn!("Could not set the playback rate: {error:?}");
                }
                if let Err(error) = player.set_volume(self.volume.get()) {
                    warn!("Could not set the volume: {error:?}");
                }
                if let Err(error) = player.play() {
                    error!("Could not play media: {error:?}");
                }
            }
        }
        self.upcast::<Node>().dirty(cx.no_gc(), NodeDamage::Other);
        self.update_keep_alive();
        self.check_player_use();
    }

    /// Looks, in a task of its own, whether the element keeps a player that it need not keep, and
    /// whether another element waits for one.
    pub(super) fn check_player_use(&self) {
        let this = Trusted::new(self);
        self.owner_global()
            .task_manager()
            .media_element_task_source()
            .queue(task!(check_player_use: move |cx| {
                let this = this.root();
                this.give_back_what_nobody_started(cx);
                this.wake_waiting_elements();
            }));
    }

    /// An element that nobody has started and that is out of view keeps no player: it has what it
    /// shows as soon as it has loaded.
    fn give_back_what_nobody_started(&self, cx: &mut JSContext) {
        let loaded = self.fired_loadeddata_event.get() &&
            (self.network_state.get() == NetworkState::Idle ||
                self.current_fetch_context
                    .borrow()
                    .as_ref()
                    .is_some_and(|context| {
                        matches!(context.cancel_reason(), Some(CancelReason::Backoff))
                    }));
        if loaded &&
            self.is_unstarted() &&
            self.can_be_suspended() &&
            !self.in_view(cx) &&
            self.hold_the_resource()
        {
            self.suspend(cx);
        }
    }

    fn is_waiting(&self) -> bool {
        self.player_use.state.get() == PlayerState::Waiting || self.player_use.wants_player.get()
    }

    /// The elements of the kind that wait for a player. Those that were told to play go first,
    /// then the longest waiting.
    fn waiting_elements(kind: MediaPlayerKind) -> Vec<DomRoot<HTMLMediaElement>> {
        let mut waiting = ScriptThread::media_elements();
        waiting.retain(|element| {
            element.player_kind() == kind &&
                element.is_waiting() &&
                element.owner_document().is_fully_active()
        });
        waiting.sort_by_key(|element| (element.Paused(), element.player_use.last_used.get()));
        waiting
    }

    /// Gives the places that are free, or can be made free, to elements that wait, in a task.
    pub(super) fn wake_waiting_elements(&self) {
        let Some(first) = Self::waiting_elements(self.player_kind())
            .into_iter()
            .next()
        else {
            return;
        };
        // The task is that of an element that waits, whose document is still there.
        let this = Trusted::new(&*first);
        first
            .owner_global()
            .task_manager()
            .media_element_task_source()
            .queue(task!(give_free_places: move |cx| {
                this.root().give_free_places(cx);
            }));
    }

    /// Asks again for the elements that wait, one after another. Once one of them got no player,
    /// the others of its sort are not asked: there is nothing for them either.
    fn give_free_places(&self, cx: &mut JSContext) {
        let kind = self.player_kind();
        let (mut none_in_background, mut none_for_others) = (false, false);
        for element in Self::waiting_elements(kind) {
            let background = element.is_background(cx);
            let none = if background {
                none_in_background
            } else {
                none_for_others
            };
            // One that is in view and will not get a place at all is still asked: it fails then.
            if none &&
                (background ||
                    element.player_use.wants_player.get() ||
                    element.a_place_will_be_free(kind))
            {
                continue;
            }
            let mut realm = enter_auto_realm(cx, &*element);
            element.retry_waiting(&mut realm);
            if element.player_use.slot.borrow().is_none() {
                if background {
                    none_in_background = true;
                } else {
                    none_for_others = true;
                }
            }
        }
    }

    /// Wakes the elements that wait when one of them has come into view: it may take a player
    /// that it could not take before. Called when the rendering of a document is updated.
    pub(crate) fn wake_what_came_into_view(cx: &mut JSContext, document: &Document) {
        for element in ScriptThread::media_elements() {
            if !element.is_waiting() || !std::ptr::eq(&*element.owner_document(), document) {
                continue;
            }
            let in_view = element.in_view(cx);
            if !element.player_use.waits_in_view.replace(in_view) && in_view {
                element.wake_waiting_elements();
            }
        }
    }

    fn retry_waiting(&self, cx: &mut JSContext) {
        let waiting = self.player_use.state.get() == PlayerState::Waiting;
        if !self.is_waiting() {
            return;
        }
        if !self.need_player(cx, false, true) && waiting {
            self.refused_a_player.set(true);
            self.player_use.state.set(PlayerState::Normal);
            *self.player_use.pending.borrow_mut() = None;
            self.resource_selection_algorithm_failure_steps(cx);
        }
    }

    /// `preload` or `autoplay` changed: fetch now what was not to be fetched.
    pub(super) fn queue_fetch_what_was_put_off(&self) {
        let this = Trusted::new(self);
        let generation_id = self.generation_id.get();
        self.owner_global()
            .task_manager()
            .media_element_task_source()
            .queue(task!(fetch_what_was_put_off: move |cx| {
                let this = this.root();
                if generation_id == this.generation_id.get() &&
                    this.player_use.state.get() == PlayerState::NotFetched &&
                    !this.need_player(cx, false, false)
                {
                    this.refused_a_player.set(true);
                    this.player_use.state.set(PlayerState::Normal);
                    this.resource_selection_algorithm_failure_steps(cx);
                }
            }));
    }

    /// Asks for a player again for a suspended element that was told to seek.
    pub(super) fn queue_need_player(&self) {
        let this = Trusted::new(self);
        let generation_id = self.generation_id.get();
        self.owner_global()
            .task_manager()
            .media_element_task_source()
            .queue(task!(need_player: move |cx| {
                let this = this.root();
                if generation_id == this.generation_id.get() &&
                    this.seeking.get() &&
                    !this.need_player(cx, false, false)
                {
                    // The seek is answered when there is a player again.
                    this.player_use.wants_player.set(true);
                }
            }));
    }
}
