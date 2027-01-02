/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::cell::Cell;

use dom_struct::dom_struct;
use js::context::JSContext;
use script_bindings::cell::DomRefCell;
use script_bindings::reflector::reflect_dom_object;
use servo_media_segments::{Appended, MediaType, SegmentBuffer, Update};
use stylo_atoms::Atom;

use crate::dom::bindings::buffer_source::get_buffer_source_copy;
use crate::dom::bindings::codegen::Bindings::HTMLMediaElementBinding::HTMLMediaElementMethods;
use crate::dom::bindings::codegen::Bindings::MediaSourceBinding::{
    EndOfStreamError, MediaSourceMethods, ReadyState,
};
use crate::dom::bindings::codegen::Bindings::SourceBufferBinding::SourceBufferMethods;
use crate::dom::bindings::codegen::UnionTypes::ArrayBufferViewOrArrayBuffer;
use crate::dom::bindings::error::{Error, ErrorResult, Fallible};
use crate::dom::bindings::inheritance::Castable;
use crate::dom::bindings::num::Finite;
use crate::dom::bindings::refcounted::Trusted;
use crate::dom::bindings::reflector::DomGlobal;
use crate::dom::bindings::root::{DomRoot, MutNullableDom};
use crate::dom::eventtarget::EventTarget;
use crate::dom::media::mediasource::MediaSource;
use crate::dom::timeranges::{TimeRanges, TimeRangesContainer};
use crate::dom::window::Window;

#[derive(Clone, Copy, JSTraceable, MallocSizeOf, PartialEq)]
enum Updating {
    No,
    Appending,
    Removing,
}

/// <https://w3c.github.io/media-source/#dom-sourcebuffer>
#[dom_struct]
pub(crate) struct SourceBuffer {
    eventtarget: EventTarget,
    /// `None` once it is removed from its `MediaSource`.
    source: MutNullableDom<MediaSource>,
    /// The reader holds at most one segment that has not arrived, and the list no frame data.
    #[no_trace]
    #[ignore_malloc_size_of = "a crate without memory reports"]
    buffer: DomRefCell<SegmentBuffer>,
    updating: Cell<Updating>,
    /// What the player calls the sound of this buffer by.
    track: u32,
    /// A task for an append or removal that was broken off does nothing.
    generation: Cell<u32>,
}

impl SourceBuffer {
    fn new_inherited(source: &MediaSource, media_type: MediaType, track: u32) -> SourceBuffer {
        SourceBuffer {
            eventtarget: EventTarget::new_inherited(),
            source: MutNullableDom::new(Some(source)),
            buffer: DomRefCell::new(SegmentBuffer::new(media_type)),
            updating: Cell::new(Updating::No),
            track,
            generation: Cell::new(0),
        }
    }

    pub(crate) fn new(
        cx: &mut JSContext,
        window: &Window,
        source: &MediaSource,
        media_type: MediaType,
        track: u32,
    ) -> DomRoot<SourceBuffer> {
        reflect_dom_object(
            cx,
            Box::new(SourceBuffer::new_inherited(source, media_type, track)),
            window,
        )
    }

    pub(crate) fn is_updating(&self) -> bool {
        self.updating.get() != Updating::No
    }

    pub(crate) fn ranges(&self, ended: bool) -> Vec<(f64, f64)> {
        self.buffer.borrow().frames().buffered(ended)
    }

    fn is_in_media_segment(&self) -> bool {
        self.buffer.borrow().in_media_segment()
    }

    pub(crate) fn highest_end(&self) -> f64 {
        self.buffer.borrow().frames().highest_end()
    }

    pub(crate) fn last_start(&self) -> f64 {
        self.buffer.borrow().frames().last_start()
    }

    /// For the end of the stream: the last frame gets no follower to tell its duration.
    pub(crate) fn flush(&self) {
        // A full list takes no more.
        let _ = self.buffer.borrow_mut().flush();
        self.tell_player();
    }

    /// Passes on to the element's player what the list did. Only an append brings a new
    /// initialization segment: see [`Self::tell_player_of_append`].
    fn tell_player(&self) {
        let updates = self.buffer.borrow_mut().take_updates();
        if let Some(element) = self.source.get().and_then(|source| source.element()) {
            element.media_source_frames(self.track, updates);
        }
    }

    fn tell_player_of_append(&self, cx: &mut JSContext) {
        let updates = self.buffer.borrow_mut().take_updates();
        let Some(element) = self.source.get().and_then(|source| source.element()) else {
            return;
        };
        let mut frames = Vec::new();
        for update in updates {
            match update {
                Update::Sound(sound) => {
                    element.media_source_frames(self.track, std::mem::take(&mut frames));
                    element.media_source_sound(cx, self.track, sound);
                },
                update => frames.push(update),
            }
        }
        element.media_source_frames(self.track, frames);
    }

    /// The source lets go of the buffer, and of what it holds.
    pub(crate) fn removed_from_source(&self) {
        self.break_off();
        {
            let mut buffer = self.buffer.borrow_mut();
            buffer.abort();
            buffer.remove(0., f64::INFINITY);
        }
        self.tell_player();
        if let Some(element) = self.source.get().and_then(|source| source.element()) {
            element.media_source_track_removed(self.track);
        }
        self.source.set(None);
    }

    /// Breaks off an append or removal, with the events that say so.
    fn break_off(&self) {
        if self.is_updating() {
            self.generation.set(self.generation.get().wrapping_add(1));
            self.updating.set(Updating::No);
            self.queue_event("abort");
            self.queue_event("updateend");
        }
    }

    fn queue_event(&self, name: &str) {
        self.global()
            .task_manager()
            .media_element_task_source()
            .queue_simple_event(self.upcast(), Atom::from(name));
    }

    fn source(&self) -> Fallible<DomRoot<MediaSource>> {
        self.source
            .get()
            .ok_or_else(|| Error::InvalidState(Some("The SourceBuffer has been removed".into())))
    }

    /// The source, if the buffer can be changed now.
    fn idle_source(&self) -> Fallible<DomRoot<MediaSource>> {
        let source = self.source()?;
        if self.is_updating() {
            return Err(Error::InvalidState(Some(
                "The SourceBuffer is updating".into(),
            )));
        }
        Ok(source)
    }

    /// <https://w3c.github.io/media-source/#sourcebuffer-buffer-append>
    fn run_append(&self, cx: &mut JSContext, data: &[u8]) {
        let Some(source) = self.source.get() else {
            return;
        };
        let mut appended = Appended::default();
        let result = self.buffer.borrow_mut().append(data, &mut appended);
        if let Some(duration) = appended.first_init {
            source.first_init_segment(self, duration);
        }
        source.frames_appended(self.highest_end());
        let generation = self.generation.get();
        self.tell_player_of_append(cx);
        // The element may fail at once, and a listener of that may break this append off.
        if self.generation.get() != generation {
            return;
        }
        self.updating.set(Updating::No);
        match result {
            Ok(()) => {
                self.queue_event("update");
                self.queue_event("updateend");
            },
            // <https://w3c.github.io/media-source/#sourcebuffer-append-error>
            Err(error) => {
                debug!("An append to a SourceBuffer failed: {error:?}");
                self.buffer.borrow_mut().abort();
                self.tell_player();
                self.queue_event("error");
                self.queue_event("updateend");
                source.end_of_stream(cx, Some(EndOfStreamError::Decode));
            },
        }
    }
}

impl SourceBufferMethods<crate::DomTypeHolder> for SourceBuffer {
    /// <https://w3c.github.io/media-source/#dom-sourcebuffer-updating>
    fn Updating(&self) -> bool {
        self.is_updating()
    }

    /// <https://w3c.github.io/media-source/#dom-sourcebuffer-buffered>
    fn GetBuffered(&self, cx: &mut JSContext) -> Fallible<DomRoot<TimeRanges>> {
        let source = self.source()?;
        let mut buffered = TimeRangesContainer::default();
        for (start, end) in self.ranges(source.is_ended()) {
            let _ = buffered.add(start, end);
        }
        Ok(TimeRanges::new(cx, self.global().as_window(), buffered))
    }

    /// <https://w3c.github.io/media-source/#dom-sourcebuffer-timestampoffset>
    fn TimestampOffset(&self) -> Finite<f64> {
        Finite::wrap(self.buffer.borrow().timestamp_offset())
    }

    /// <https://w3c.github.io/media-source/#dom-sourcebuffer-timestampoffset>
    fn SetTimestampOffset(&self, value: Finite<f64>) -> ErrorResult {
        self.idle_source()?.reopen();
        // The rest of a segment would get another offset than its start.
        if self.is_in_media_segment() {
            return Err(Error::InvalidState(Some(
                "A media segment has not ended".into(),
            )));
        }
        self.buffer.borrow_mut().set_timestamp_offset(*value);
        Ok(())
    }

    // https://w3c.github.io/media-source/#dom-sourcebuffer-onupdatestart
    event_handler!(updatestart, GetOnupdatestart, SetOnupdatestart);

    // https://w3c.github.io/media-source/#dom-sourcebuffer-onupdate
    event_handler!(update, GetOnupdate, SetOnupdate);

    // https://w3c.github.io/media-source/#dom-sourcebuffer-onupdateend
    event_handler!(updateend, GetOnupdateend, SetOnupdateend);

    // https://w3c.github.io/media-source/#dom-sourcebuffer-onerror
    event_handler!(error, GetOnerror, SetOnerror);

    // https://w3c.github.io/media-source/#dom-sourcebuffer-onabort
    event_handler!(abort, GetOnabort, SetOnabort);

    /// <https://w3c.github.io/media-source/#dom-sourcebuffer-appendbuffer>
    fn AppendBuffer(&self, data: ArrayBufferViewOrArrayBuffer) -> ErrorResult {
        // <https://w3c.github.io/media-source/#sourcebuffer-prepare-append>
        let source = self.idle_source()?;
        let element = source.element();
        if element
            .as_ref()
            .is_some_and(|element| element.GetError().is_some())
        {
            return Err(Error::InvalidState(Some(
                "The media element has failed".into(),
            )));
        }
        source.reopen();
        let data = match data {
            ArrayBufferViewOrArrayBuffer::ArrayBufferView(view) => {
                get_buffer_source_copy((&view).into())
            },
            ArrayBufferViewOrArrayBuffer::ArrayBuffer(buffer) => {
                get_buffer_source_copy((&buffer).into())
            },
        };
        let position = element.map_or(0., |element| *element.CurrentTime());
        let room = self.buffer.borrow_mut().make_room(position, data.len());
        // What was dropped for room is gone also when there is still none.
        self.tell_player();
        if !room {
            return Err(Error::QuotaExceeded {
                quota: None,
                requested: None,
            });
        }

        self.updating.set(Updating::Appending);
        self.queue_event("updatestart");
        let this = Trusted::new(self);
        let generation = self.generation.get();
        self.global()
            .task_manager()
            .media_element_task_source()
            .queue(task!(source_buffer_append: move |cx| {
                let this = this.root();
                if this.generation.get() == generation {
                    this.run_append(cx, &data);
                }
            }));
        Ok(())
    }

    /// <https://w3c.github.io/media-source/#dom-sourcebuffer-abort>
    fn Abort(&self) -> ErrorResult {
        let source = self.source()?;
        if source.ReadyState() != ReadyState::Open || self.updating.get() == Updating::Removing {
            return Err(Error::InvalidState(Some(
                "The SourceBuffer cannot be aborted now".into(),
            )));
        }
        self.break_off();
        self.buffer.borrow_mut().abort();
        self.tell_player();
        Ok(())
    }

    /// <https://w3c.github.io/media-source/#dom-sourcebuffer-remove>
    fn Remove(&self, start: Finite<f64>, end: f64) -> ErrorResult {
        let source = self.idle_source()?;
        let duration = source.Duration();
        // A NaN duration or end fails both comparisons.
        if duration.is_nan() || *start < 0. || *start > duration || end.is_nan() || end <= *start {
            return Err(Error::Type(c"The range is not one".to_owned()));
        }
        source.reopen();
        self.updating.set(Updating::Removing);
        self.queue_event("updatestart");
        let this = Trusted::new(self);
        let generation = self.generation.get();
        let start = *start;
        self.global()
            .task_manager()
            .media_element_task_source()
            .queue(task!(source_buffer_remove: move || {
                let this = this.root();
                if this.generation.get() == generation {
                    this.buffer.borrow_mut().remove(start, end);
                    this.tell_player();
                    this.updating.set(Updating::No);
                    this.queue_event("update");
                    this.queue_event("updateend");
                }
            }));
        Ok(())
    }
}
