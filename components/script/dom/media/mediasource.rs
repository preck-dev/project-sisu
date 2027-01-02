/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::cell::Cell;

use dom_struct::dom_struct;
use js::context::JSContext;
use js::rust::HandleObject;
use script_bindings::reflector::reflect_dom_object_with_proto;
use servo_config::pref;
use servo_media_segments::{MediaType, buffered_by_all, parse_type};
use stylo_atoms::Atom;

use crate::dom::bindings::codegen::Bindings::MediaSourceBinding::{
    EndOfStreamError, MediaSourceMethods, ReadyState,
};
use crate::dom::bindings::error::{Error, ErrorResult, Fallible};
use crate::dom::bindings::inheritance::Castable;
use crate::dom::bindings::num::Finite;
use crate::dom::bindings::reflector::DomGlobal;
use crate::dom::bindings::root::{Dom, DomRoot, MutNullableDom};
use crate::dom::bindings::str::DOMString;
use crate::dom::eventtarget::EventTarget;
use crate::dom::html::htmlmediaelement::HTMLMediaElement;
use crate::dom::media::sourcebuffer::SourceBuffer;
use crate::dom::media::sourcebufferlist::SourceBufferList;
use crate::dom::timeranges::TimeRangesContainer;
use crate::dom::window::Window;

const MAX_SOURCE_BUFFERS: usize = 4;

/// <https://w3c.github.io/media-source/#dom-mediasource>
///
/// Behind `dom_mediasource_enabled` (issue #2699). A media element can be given a
/// `MediaSource`, which opens it. The sound of what is appended to its buffers is played, by a
/// backend that takes frames. Pictures are not, so no type is claimed outside tests.
#[dom_struct]
pub(crate) struct MediaSource {
    eventtarget: EventTarget,
    source_buffers: Dom<SourceBufferList>,
    active_source_buffers: Dom<SourceBufferList>,
    ready_state: Cell<ReadyState>,
    duration: Cell<f64>,
    /// <https://w3c.github.io/media-source/#dfn-live-seekable-range>
    live_seekable_range: Cell<Option<(f64, f64)>>,
    /// The media element that this source is attached to, while it is not "closed".
    element: MutNullableDom<HTMLMediaElement>,
    /// Buffers ever made: what the player calls the next one's sound by.
    buffers_made: Cell<u32>,
}

impl MediaSource {
    fn new_inherited(
        source_buffers: &SourceBufferList,
        active_source_buffers: &SourceBufferList,
    ) -> MediaSource {
        MediaSource {
            eventtarget: EventTarget::new_inherited(),
            source_buffers: Dom::from_ref(source_buffers),
            active_source_buffers: Dom::from_ref(active_source_buffers),
            ready_state: Cell::new(ReadyState::Closed),
            duration: Cell::new(f64::NAN),
            live_seekable_range: Cell::new(None),
            element: Default::default(),
            buffers_made: Cell::new(0),
        }
    }

    fn new(
        cx: &mut JSContext,
        window: &Window,
        proto: Option<HandleObject>,
    ) -> DomRoot<MediaSource> {
        let source_buffers = SourceBufferList::new(cx, window);
        let active_source_buffers = SourceBufferList::new(cx, window);
        reflect_dom_object_with_proto(
            cx,
            Box::new(MediaSource::new_inherited(
                &source_buffers,
                &active_source_buffers,
            )),
            window,
            proto,
        )
    }

    /// The type, if segments of it can be read and played. A page chooses what it sends by
    /// this answer, so nothing is claimed before it plays.
    fn supported_type(type_: &DOMString) -> Option<MediaType> {
        parse_type(&type_.str()).filter(|_| pref!(dom_testing_mediasource_types_enabled))
    }

    /// <https://w3c.github.io/media-source/#mediasource-attach>
    ///
    /// `false` if the source is attached already.
    pub(crate) fn attach(&self, element: &HTMLMediaElement) -> bool {
        if self.ready_state.get() != ReadyState::Closed {
            return false;
        }
        self.element.set(Some(element));
        self.ready_state.set(ReadyState::Open);
        self.queue_event("sourceopen");
        true
    }

    /// <https://w3c.github.io/media-source/#mediasource-detach>
    ///
    /// The element sets its own duration: it runs its load algorithm.
    pub(crate) fn detach(&self) {
        self.active_source_buffers.clear();
        for buffer in self.source_buffers.all() {
            buffer.removed_from_source();
        }
        self.source_buffers.clear();
        self.element.set(None);
        self.ready_state.set(ReadyState::Closed);
        self.duration.set(f64::NAN);
        self.live_seekable_range.set(None);
        self.queue_event("sourceclose");
    }

    pub(crate) fn element(&self) -> Option<DomRoot<HTMLMediaElement>> {
        self.element.get()
    }

    pub(crate) fn is_ended(&self) -> bool {
        self.ready_state.get() == ReadyState::Ended
    }

    /// What is appended, removed or shifted after `endOfStream` opens the source again.
    pub(crate) fn reopen(&self) {
        if self.is_ended() {
            self.ready_state.set(ReadyState::Open);
            self.queue_event("sourceopen");
        }
    }

    /// <https://w3c.github.io/media-source/#sourcebuffer-init-segment-received>
    ///
    /// The duration of the first initialization segment, and the buffer becomes active.
    pub(crate) fn first_init_segment(&self, buffer: &SourceBuffer, duration: Option<f64>) {
        if self.duration.get().is_nan() {
            self.change_duration(duration.unwrap_or(f64::INFINITY));
        }
        // Every buffer, until there are track lists: by the standard one whose tracks are
        // not enabled, such as a second one with only sound, is not active.
        let all = self.source_buffers.all();
        let later = all
            .iter()
            .position(|held| &**held == buffer)
            .map_or(&all[..0], |index| &all[index + 1..]);
        self.active_source_buffers.add(buffer, later);
    }

    /// Frames that end after the duration make it longer.
    pub(crate) fn frames_appended(&self, highest_end: f64) {
        if highest_end > self.duration.get() {
            self.change_duration(highest_end);
        }
    }

    /// <https://w3c.github.io/media-source/#htmlmediaelement-extensions-buffered>
    ///
    /// Where every active buffer has frames.
    pub(crate) fn buffered(&self) -> TimeRangesContainer {
        let ended = self.is_ended();
        let lists = self
            .active_source_buffers
            .all()
            .iter()
            .map(|buffer| buffer.ranges(ended))
            .collect();
        let mut buffered = TimeRangesContainer::default();
        for (start, end) in buffered_by_all(lists, ended) {
            let _ = buffered.add(start, end);
        }
        buffered
    }

    /// <https://w3c.github.io/media-source/#htmlmediaelement-extensions-seekable>
    pub(crate) fn seekable(&self) -> TimeRangesContainer {
        let mut seekable = TimeRangesContainer::default();
        let duration = self.duration.get();
        if duration.is_infinite() {
            let buffered = self.buffered();
            let first = buffered.start(0).ok();
            let last = buffered
                .len()
                .checked_sub(1)
                .and_then(|index| buffered.end(index).ok());
            if let Some((start, end)) = self.live_seekable_range.get() {
                let _ = seekable.add(
                    first.map_or(start, |first| first.min(start)),
                    last.map_or(end, |last| last.max(end)),
                );
            } else if let Some(last) = last {
                let _ = seekable.add(0., last);
            }
        } else if !duration.is_nan() {
            let _ = seekable.add(0., duration);
        }
        seekable
    }

    fn queue_event(&self, name: &str) {
        self.global()
            .task_manager()
            .media_element_task_source()
            .queue_simple_event(self.upcast(), Atom::from(name));
    }

    /// <https://w3c.github.io/media-source/#duration-change-algorithm>
    fn change_duration(&self, duration: f64) {
        if self.duration.get() == duration {
            return;
        }
        self.duration.set(duration);
        if let Some(element) = self.element.get() {
            element.media_source_duration_changed(duration);
        }
    }

    /// <https://w3c.github.io/media-source/#dfn-end-of-stream>
    pub(crate) fn end_of_stream(&self, cx: &mut JSContext, error: Option<EndOfStreamError>) {
        self.ready_state.set(ReadyState::Ended);
        self.queue_event("sourceended");
        match error {
            // The duration becomes the highest end time of the buffers.
            None => {
                let highest_end = self
                    .source_buffers
                    .all()
                    .iter()
                    .map(|buffer| {
                        buffer.flush();
                        buffer.highest_end()
                    })
                    .fold(0., f64::max);
                self.change_duration(highest_end);
                if let Some(element) = self.element.get() {
                    element.media_source_ended();
                }
            },
            // A network or a decode error. An element that has no metadata takes both as a
            // resource that could not be had, one that has as media that is corrupted.
            Some(_) => {
                if let Some(element) = self.element.get() {
                    element.media_source_failed(cx);
                }
            },
        }
    }

    fn check_not_updating(&self) -> ErrorResult {
        let buffers = self.source_buffers.all();
        if buffers.iter().any(|buffer| buffer.is_updating()) {
            return Err(Error::InvalidState(Some(
                "A SourceBuffer is updating".into(),
            )));
        }
        Ok(())
    }

    fn check_open(&self) -> ErrorResult {
        if self.ready_state.get() != ReadyState::Open {
            return Err(Error::InvalidState(Some(
                "The MediaSource is not open".into(),
            )));
        }
        Ok(())
    }
}

impl MediaSourceMethods<crate::DomTypeHolder> for MediaSource {
    /// <https://w3c.github.io/media-source/#dom-mediasource-constructor>
    fn Constructor(
        cx: &mut JSContext,
        window: &Window,
        proto: Option<HandleObject>,
    ) -> DomRoot<MediaSource> {
        MediaSource::new(cx, window, proto)
    }

    /// <https://w3c.github.io/media-source/#dom-mediasource-sourcebuffers>
    fn SourceBuffers(&self) -> DomRoot<SourceBufferList> {
        DomRoot::from_ref(&*self.source_buffers)
    }

    /// <https://w3c.github.io/media-source/#dom-mediasource-activesourcebuffers>
    fn ActiveSourceBuffers(&self) -> DomRoot<SourceBufferList> {
        DomRoot::from_ref(&*self.active_source_buffers)
    }

    /// <https://w3c.github.io/media-source/#dom-mediasource-readystate>
    fn ReadyState(&self) -> ReadyState {
        self.ready_state.get()
    }

    /// <https://w3c.github.io/media-source/#dom-mediasource-duration>
    fn Duration(&self) -> f64 {
        // NaN while closed: `detach` sets it back.
        self.duration.get()
    }

    /// <https://w3c.github.io/media-source/#dom-mediasource-duration>
    fn SetDuration(&self, value: f64) -> ErrorResult {
        if value.is_nan() || value < 0. {
            return Err(Error::Type(c"The duration must be zero or more".to_owned()));
        }
        self.check_open()?;
        self.check_not_updating()?;
        let mut highest_end: f64 = 0.;
        for buffer in self.source_buffers.all() {
            if value < buffer.last_start() {
                return Err(Error::InvalidState(Some(
                    "Frames are buffered after the new duration".into(),
                )));
            }
            highest_end = highest_end.max(buffer.highest_end());
        }
        self.change_duration(value.max(highest_end));
        Ok(())
    }

    // https://w3c.github.io/media-source/#dom-mediasource-onsourceopen
    event_handler!(sourceopen, GetOnsourceopen, SetOnsourceopen);

    // https://w3c.github.io/media-source/#dom-mediasource-onsourceended
    event_handler!(sourceended, GetOnsourceended, SetOnsourceended);

    // https://w3c.github.io/media-source/#dom-mediasource-onsourceclose
    event_handler!(sourceclose, GetOnsourceclose, SetOnsourceclose);

    /// <https://w3c.github.io/media-source/#dom-mediasource-addsourcebuffer>
    fn AddSourceBuffer(
        &self,
        cx: &mut JSContext,
        type_: DOMString,
    ) -> Fallible<DomRoot<SourceBuffer>> {
        if type_.is_empty() {
            return Err(Error::Type(c"The type is empty".to_owned()));
        }
        let Some(media_type) = MediaSource::supported_type(&type_) else {
            return Err(Error::NotSupported(Some(
                "The type is not supported".into(),
            )));
        };
        if self.source_buffers.all().len() >= MAX_SOURCE_BUFFERS {
            return Err(Error::QuotaExceeded {
                quota: None,
                requested: None,
            });
        }
        self.check_open()?;
        let track = self.buffers_made.get();
        self.buffers_made.set(track.wrapping_add(1));
        let buffer = SourceBuffer::new(cx, self.global().as_window(), self, media_type, track);
        self.source_buffers.add(&buffer, &[]);
        Ok(buffer)
    }

    /// <https://w3c.github.io/media-source/#dom-mediasource-removesourcebuffer>
    fn RemoveSourceBuffer(&self, source_buffer: &SourceBuffer) -> ErrorResult {
        if !self.source_buffers.contains(source_buffer) {
            return Err(Error::NotFound(Some(
                "The SourceBuffer is not one of this MediaSource".into(),
            )));
        }
        source_buffer.removed_from_source();
        self.active_source_buffers.remove(source_buffer);
        self.source_buffers.remove(source_buffer);
        Ok(())
    }

    /// <https://w3c.github.io/media-source/#dom-mediasource-endofstream>
    fn EndOfStream(&self, cx: &mut JSContext, error: Option<EndOfStreamError>) -> ErrorResult {
        self.check_open()?;
        self.check_not_updating()?;
        self.end_of_stream(cx, error);
        Ok(())
    }

    /// <https://w3c.github.io/media-source/#dom-mediasource-setliveseekablerange>
    fn SetLiveSeekableRange(&self, start: Finite<f64>, end: Finite<f64>) -> ErrorResult {
        self.check_open()?;
        if *start < 0. || *start > *end {
            return Err(Error::Type(c"The range is not one".to_owned()));
        }
        self.live_seekable_range.set(Some((*start, *end)));
        Ok(())
    }

    /// <https://w3c.github.io/media-source/#dom-mediasource-clearliveseekablerange>
    fn ClearLiveSeekableRange(&self) -> ErrorResult {
        self.check_open()?;
        self.live_seekable_range.set(None);
        Ok(())
    }

    /// <https://w3c.github.io/media-source/#dom-mediasource-istypesupported>
    fn IsTypeSupported(_window: &Window, type_: DOMString) -> bool {
        MediaSource::supported_type(&type_).is_some()
    }
}
