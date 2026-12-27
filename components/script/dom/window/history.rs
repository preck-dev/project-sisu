/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::cell::Cell;
use std::cmp::Ordering;

use dom_struct::dom_struct;
use js::context::JSContext;
use js::jsapi::Heap;
use js::jsval::{JSVal, NullValue, UndefinedValue};
use js::rust::{HandleValue, MutableHandleValue};
use net_traits::CoreResourceMsg;
use profile_traits::generic_channel;
use rustc_hash::FxHashSet;
use script_bindings::cell::DomRefCell;
use script_bindings::js::JS_ClearPendingException;
use script_bindings::reflector::{Reflector, reflect_dom_object};
use script_traits::RestoredHistoryState;
use servo_base::generic_channel::GenericSend;
use servo_base::id::HistoryStateId;
use servo_constellation_traits::{
    HistoryTraversalSource, ScriptToConstellationMessage, SessionHistoryTraversalRequest,
    StructuredSerializedData, TraversalDirection,
};
use servo_url::ServoUrl;

use crate::dom::bindings::codegen::Bindings::HistoryBinding::HistoryMethods;
use crate::dom::bindings::codegen::Bindings::LocationBinding::Location_Binding::LocationMethods;
use crate::dom::bindings::codegen::Bindings::WindowBinding::WindowMethods;
use crate::dom::bindings::error::{Error, ErrorResult, Fallible};
use crate::dom::bindings::inheritance::Castable;
use crate::dom::bindings::reflector::DomGlobal;
use crate::dom::bindings::root::{AsHandleValue, Dom, DomRoot};
use crate::dom::bindings::str::{DOMString, USVString};
use crate::dom::bindings::structuredclone;
use crate::dom::event::Event;
use crate::dom::eventtarget::EventTarget;
use crate::dom::hashchangeevent::HashChangeEvent;
use crate::dom::popstateevent::PopStateEvent;
use crate::dom::window::Window;

enum PushOrReplace {
    Push,
    Replace,
}

/// <https://html.spec.whatwg.org/multipage/#the-history-interface>
#[dom_struct]
pub(crate) struct History {
    reflector_: Reflector,
    window: Dom<Window>,
    #[ignore_malloc_size_of = "mozjs"]
    state: Heap<JSVal>,
    #[no_trace]
    state_id: Cell<Option<HistoryStateId>>,
    /// The states that this window stored. An entry of a page that history loaded again has a
    /// state of the document before, which this one must neither replace nor remove.
    #[no_trace]
    own_states: DomRefCell<FxHashSet<HistoryStateId>>,
}

impl History {
    pub(crate) fn new_inherited(window: &Window) -> History {
        History {
            reflector_: Reflector::new(),
            window: Dom::from_ref(window),
            state: Heap::default(),
            state_id: Cell::new(None),
            own_states: Default::default(),
        }
    }

    pub(crate) fn new(cx: &mut JSContext, window: &Window) -> DomRoot<History> {
        let dom_root = reflect_dom_object(cx, Box::new(History::new_inherited(window)), window);
        dom_root.state.set(NullValue());
        dom_root
    }
}

impl History {
    fn traverse_history(&self, direction: TraversalDirection) -> ErrorResult {
        if !self.window.Document().is_fully_active() {
            return Err(Error::Security(Some("Document is not fully active".into())));
        }
        let _ = self
            .window
            .as_global_scope()
            .script_to_constellation_chan()
            .send(ScriptToConstellationMessage::TraverseHistory(
                SessionHistoryTraversalRequest::new(
                    self.window.webview_id(),
                    direction,
                    HistoryTraversalSource::Script,
                ),
            ));
        Ok(())
    }

    /// <https://html.spec.whatwg.org/multipage/#history-traversal>
    /// Steps 5-16
    pub(crate) fn activate_state(
        &self,
        cx: &mut JSContext,
        state_id: Option<HistoryStateId>,
        url: ServoUrl,
        sent: Option<RestoredHistoryState>,
    ) {
        // Steps 5
        let document = self.window.Document();
        let old_url = document.url();
        // The entry is not one of this document: its address is never put on it, and its state
        // is not asked for.
        if !old_url.can_be_rewritten_to(&url) {
            warn!("Ignoring a history entry that is not of this document");
            return;
        }
        document.set_url(url.clone());

        // Step 6
        let hash_changed = old_url.fragment() != url.fragment();

        // Step 8
        if let Some(fragment) = url.fragment() {
            document.scroll_to_the_fragment(cx, fragment);
        }

        // Step 11
        self.state_id.set(state_id);
        let serialized_data = match state_id {
            Some(state_id) if sent.is_some() => sent
                .filter(|state| state.id == state_id && self.may_have(state))
                .map(|state| state.data),
            // Another document's state, also one of the same process, comes only as sent.
            Some(state_id) if self.own_states.borrow().contains(&state_id) => {
                let (tx, rx) =
                    generic_channel::channel(self.global().time_profiler_chan().clone()).unwrap();
                let _ = self
                    .window
                    .as_global_scope()
                    .resource_threads()
                    .send(CoreResourceMsg::GetHistoryState(state_id, tx));
                // The first process drops the request of a process that may not read it.
                rx.recv().ok().flatten()
            },
            _ => None,
        };

        self.restore_state(
            cx,
            serialized_data.and_then(|data| Self::decode_state(&data)),
        );

        // TODO: Queue events on DOM Manipulation task source if non-blocking flag is set.
        // Step 16.1
        // Another entry is shown, also if neither this one nor the last one has a state.
        self.fire_popstate(cx);

        // Step 16.3
        if hash_changed {
            let event = HashChangeEvent::new(
                cx,
                &self.window,
                atom!("hashchange"),
                false,
                false,
                old_url.into_string(),
                url.into_string(),
            );
            event
                .upcast::<Event>()
                .fire(cx, self.window.upcast::<EventTarget>());
        }
    }

    /// Whether the document has the origin of the one that stored `state`. A sandboxed
    /// document has an origin of its own, also at the same address.
    fn may_have(&self, state: &RestoredHistoryState) -> bool {
        let document = self.window.Document();
        let origin = document.origin();
        origin.immutable().is_tuple() && *origin.immutable() == state.origin
    }

    /// Give a document that history loaded again the state of its entry. No event tells of it.
    pub(crate) fn restore_loaded_state(&self, cx: &mut JSContext, state: RestoredHistoryState) {
        if !self.may_have(&state) {
            return;
        }
        self.state_id.set(Some(state.id));
        self.restore_state(cx, Self::decode_state(&state.data));
    }

    /// The entry that a fragment navigation makes has no state.
    /// <https://html.spec.whatwg.org/multipage/#navigate-fragid>
    pub(crate) fn activate_fragment_entry(&self, cx: &mut JSContext) {
        self.state_id.set(None);
        self.state.set(NullValue());
        self.fire_popstate(cx);
    }

    /// The structured data of a state, as it was stored.
    fn decode_state(stored: &[u8]) -> Option<StructuredSerializedData> {
        let data: StructuredSerializedData = postcard::from_bytes(stored)
            .inspect_err(|error| warn!("Could not decode a stored history state: {error}"))
            .ok()?;
        // A state is stored without a transfer list, so one that carries transferred objects is
        // not one that was stored here.
        if data.ports.is_some() ||
            data.transform_streams.is_some() ||
            data.transferred_image_bitmaps.is_some() ||
            data.offscreen_canvases.is_some()
        {
            warn!("Refusing a stored history state that carries transferred objects");
            return None;
        }
        Some(data)
    }

    /// Set `history.state` from `data`. It is `null` if there is no data or it cannot be read.
    /// <https://html.spec.whatwg.org/multipage/#restore-the-history-object-state>
    fn restore_state(&self, cx: &mut JSContext, data: Option<StructuredSerializedData>) {
        let Some(data) = data else {
            self.state.set(NullValue());
            return;
        };
        rooted!(&in(cx) let mut state = UndefinedValue());
        if structuredclone::read(cx, self.window.as_global_scope(), data, state.handle_mut())
            .is_err()
        {
            warn!("Error reading structuredclone data");
            // The standard has an exception of this step caught and ignored.
            JS_ClearPendingException(cx);
            state.set(NullValue());
        }
        self.state.set(state.get());
    }

    fn fire_popstate(&self, cx: &mut JSContext) {
        PopStateEvent::dispatch_jsval(
            cx,
            self.window.upcast::<EventTarget>(),
            &self.window,
            self.state.as_handle_value(),
        );
    }

    /// A state of this window's own, which the entry shown has from now on.
    fn new_state_id(&self) -> HistoryStateId {
        let state_id = HistoryStateId::new();
        self.state_id.set(Some(state_id));
        self.own_states.borrow_mut().insert(state_id);
        state_id
    }

    /// <https://html.spec.whatwg.org/multipage/#dom-history-pushstate>
    /// <https://html.spec.whatwg.org/multipage/#dom-history-replacestate>
    fn push_or_replace_state(
        &self,
        cx: &mut JSContext,
        data: HandleValue,
        _title: DOMString,
        url: Option<USVString>,
        push_or_replace: PushOrReplace,
    ) -> ErrorResult {
        // Step 1
        let document = self.window.Document();

        // Step 2
        if !document.is_fully_active() {
            return Err(Error::Security(Some("Document is not fully active".into())));
        }

        // TODO: Step 3 Optionally abort these steps
        // https://github.com/servo/servo/issues/19159

        // Step 4. Let serializedData be StructuredSerializeForStorage(data). Rethrow any exceptions.
        let serialized_data = structuredclone::write(cx, data, None)?;
        // All of it is stored: the bytes of the engine name objects that are kept beside them.
        let stored_data = postcard::to_stdvec(&serialized_data)
            .map_err(|_| Error::DataClone(Some("The state could not be stored".into())))?;

        // Step 5. Let newURL be document's URL.
        let new_url: ServoUrl = match url {
            // Step 6. If url is not null or the empty string, then:
            Some(urlstring) => {
                let document_url = document.url();

                // Step 6.1 Set newURL to the result of encoding-parsing a URL given url,
                // relative to the relevant settings object of history.
                let Ok(url) = ServoUrl::parse_with_base(Some(&document_url), &urlstring.0) else {
                    // Step 6.2 If newURL is failure, then throw a "SecurityError" DOMException.
                    return Err(Error::Security(Some("Invalid target URL".into())));
                };

                // Step 6.3 If document cannot have its URL rewritten to newURL,
                // then throw a "SecurityError" DOMException.
                if !document_url.can_be_rewritten_to(&url) {
                    return Err(Error::Security(Some(
                        "Document cannot have URL rewritten".into(),
                    )));
                }

                url
            },
            None => document.url(),
        };

        // Step 8
        let state_id = match (&push_or_replace, self.state_id.get()) {
            (PushOrReplace::Replace, Some(state_id))
                if self.own_states.borrow().contains(&state_id) =>
            {
                state_id
            },
            _ => self.new_state_id(),
        };
        // Stored before the constellation hears of it: it deletes a state that no entry names.
        let _ = self
            .window
            .as_global_scope()
            .resource_threads()
            .send(CoreResourceMsg::SetHistoryState(state_id, stored_data));
        let msg = match push_or_replace {
            PushOrReplace::Push => ScriptToConstellationMessage::PushHistoryState(
                state_id,
                new_url.clone(),
                document.url(),
            ),
            PushOrReplace::Replace => {
                ScriptToConstellationMessage::ReplaceHistoryState(state_id, new_url.clone())
            },
        };
        let _ = self
            .window
            .as_global_scope()
            .script_to_constellation_chan()
            .send(msg);

        // TODO: Step 9 Update current entry to represent a GET request
        // https://github.com/servo/servo/issues/19156

        // Step 10
        document.set_url(new_url);

        // Step 11
        // Step 12
        self.restore_state(cx, Some(serialized_data));

        // TODO: Step 13 Update Document's latest entry to current entry
        // https://github.com/servo/servo/issues/19158

        Ok(())
    }
}

impl HistoryMethods<crate::DomTypeHolder> for History {
    /// <https://html.spec.whatwg.org/multipage/#dom-history-state>
    fn GetState(&self, _cx: &mut JSContext, mut retval: MutableHandleValue) -> Fallible<()> {
        if !self.window.Document().is_fully_active() {
            return Err(Error::Security(Some("Document is not fully active".into())));
        }
        retval.set(self.state.get());
        Ok(())
    }

    /// <https://html.spec.whatwg.org/multipage/#dom-history-length>
    fn GetLength(&self) -> Fallible<u32> {
        if !self.window.Document().is_fully_active() {
            return Err(Error::Security(Some("Document is not fully active".into())));
        }

        let Some((sender, recv)) =
            generic_channel::channel(self.global().time_profiler_chan().clone())
        else {
            return Err(Error::InvalidState(Some(
                "Failed to create channel to get session history length".into(),
            )));
        };

        let msg = ScriptToConstellationMessage::JointSessionHistoryLength(sender);

        self.window
            .as_global_scope()
            .script_to_constellation_chan()
            .send(msg)
            .map_err(|_| {
                Error::InvalidState(Some("Failed to send session history length request".into()))
            })?;

        recv.recv().map_err(|_| {
            Error::InvalidState(Some("Failed to receive session history length".into()))
        })
    }

    /// <https://html.spec.whatwg.org/multipage/#dom-history-go>
    fn Go(&self, cx: &mut JSContext, delta: i32) -> ErrorResult {
        let direction = match delta.cmp(&0) {
            Ordering::Greater => TraversalDirection::Forward(delta as usize),
            Ordering::Less => TraversalDirection::Back(-delta as usize),
            Ordering::Equal => return self.window.Location(cx).Reload(cx),
        };

        self.traverse_history(direction)
    }

    /// <https://html.spec.whatwg.org/multipage/#dom-history-back>
    fn Back(&self) -> ErrorResult {
        self.traverse_history(TraversalDirection::Back(1))
    }

    /// <https://html.spec.whatwg.org/multipage/#dom-history-forward>
    fn Forward(&self) -> ErrorResult {
        self.traverse_history(TraversalDirection::Forward(1))
    }

    /// <https://html.spec.whatwg.org/multipage/#dom-history-pushstate>
    fn PushState(
        &self,
        cx: &mut JSContext,
        data: HandleValue,
        title: DOMString,
        url: Option<USVString>,
    ) -> ErrorResult {
        self.push_or_replace_state(cx, data, title, url, PushOrReplace::Push)
    }

    /// <https://html.spec.whatwg.org/multipage/#dom-history-replacestate>
    fn ReplaceState(
        &self,
        cx: &mut JSContext,
        data: HandleValue,
        title: DOMString,
        url: Option<USVString>,
    ) -> ErrorResult {
        self.push_or_replace_state(cx, data, title, url, PushOrReplace::Replace)
    }
}
