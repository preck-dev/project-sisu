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

/// <https://w3c.github.io/media-source/#dom-mediasource>
///
/// Behind `dom_mediasource_enabled` (issue #2699). A media element can be given a
/// `MediaSource`, which opens it; no type is supported yet, so it takes no data.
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

    /// Whether segments of this MIME type can be read and played. A page chooses what it
    /// sends by this answer, so nothing is claimed before it plays.
    fn is_type_supported(_type: &DOMString) -> bool {
        false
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
        self.element.set(None);
        self.ready_state.set(ReadyState::Closed);
        self.duration.set(f64::NAN);
        self.live_seekable_range.set(None);
        self.queue_event("sourceclose");
    }

    /// <https://w3c.github.io/media-source/#htmlmediaelement-extensions-seekable>
    ///
    /// Nothing is buffered yet, so nothing of the buffered ranges is added.
    pub(crate) fn seekable(&self) -> TimeRangesContainer {
        let mut seekable = TimeRangesContainer::default();
        let duration = self.duration.get();
        if duration.is_infinite() {
            if let Some((start, end)) = self.live_seekable_range.get() {
                let _ = seekable.add(start, end);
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
        self.change_duration(value);
        Ok(())
    }

    // https://w3c.github.io/media-source/#dom-mediasource-onsourceopen
    event_handler!(sourceopen, GetOnsourceopen, SetOnsourceopen);

    // https://w3c.github.io/media-source/#dom-mediasource-onsourceended
    event_handler!(sourceended, GetOnsourceended, SetOnsourceended);

    // https://w3c.github.io/media-source/#dom-mediasource-onsourceclose
    event_handler!(sourceclose, GetOnsourceclose, SetOnsourceclose);

    /// <https://w3c.github.io/media-source/#dom-mediasource-addsourcebuffer>
    fn AddSourceBuffer(&self, type_: DOMString) -> Fallible<DomRoot<SourceBuffer>> {
        if type_.is_empty() {
            return Err(Error::Type(c"The type is empty".to_owned()));
        }
        if !MediaSource::is_type_supported(&type_) {
            return Err(Error::NotSupported(Some(
                "The type is not supported".into(),
            )));
        }
        // No type is supported, so no buffer is made yet.
        Err(Error::NotSupported(Some(
            "No SourceBuffer can be made yet".into(),
        )))
    }

    /// <https://w3c.github.io/media-source/#dom-mediasource-removesourcebuffer>
    fn RemoveSourceBuffer(&self, _source_buffer: &SourceBuffer) -> ErrorResult {
        // No source buffer can be in the list yet.
        Err(Error::NotFound(Some(
            "The SourceBuffer is not one of this MediaSource".into(),
        )))
    }

    /// <https://w3c.github.io/media-source/#dom-mediasource-endofstream>
    fn EndOfStream(&self, cx: &mut JSContext, error: Option<EndOfStreamError>) -> ErrorResult {
        self.check_open()?;
        self.ready_state.set(ReadyState::Ended);
        self.queue_event("sourceended");
        match error {
            // The duration becomes the highest end time of the buffers: there are none yet.
            None => self.change_duration(0.),
            // A network or a decode error. With nothing read, the element takes both as a
            // resource that could not be had.
            Some(_) => {
                if let Some(element) = self.element.get() {
                    element.media_source_failed(cx);
                }
            },
        }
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
        MediaSource::is_type_supported(&type_)
    }
}
