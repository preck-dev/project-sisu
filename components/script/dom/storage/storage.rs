/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::collections::BTreeMap;

use dom_struct::dom_struct;
use js::context::{JSContext, NoGC};
use malloc_size_of_derive::MallocSizeOf;
use profile_traits::generic_channel;
use script_bindings::reflector::{Reflector, reflect_dom_object};
use servo_base::generic_channel::{GenericSend, SendResult};
use servo_base::id::WebViewId;
use servo_constellation_traits::ScriptToConstellationMessage;
use servo_url::{ImmutableOrigin, ServoUrl};
use storage_traits::webstorage_thread::{WebStorageThreadMsg, WebStorageType};

use crate::dom::bindings::cell::DomRefCell;
use crate::dom::bindings::codegen::Bindings::StorageBinding::StorageMethods;
use crate::dom::bindings::error::{Error, ErrorResult};
use crate::dom::bindings::inheritance::Castable;
use crate::dom::bindings::refcounted::Trusted;
use crate::dom::bindings::reflector::DomGlobal;
use crate::dom::bindings::root::DomRoot;
use crate::dom::bindings::str::DOMString;
use crate::dom::event::{Event, EventBubbles, EventCancelable};
use crate::dom::storageevent::StorageEvent;
use crate::dom::window::Window;

#[dom_struct]
pub(crate) struct Storage {
    reflector_: Reflector,
    #[no_trace]
    storage_type: WebStorageType,
    /// What a document that is embedded in another site keeps: in memory, its own alone, gone
    /// with the document. `None` for the storage of a site.
    #[no_trace]
    own: Option<DomRefCell<OwnStorage>>,
}

/// The most that a document keeps of its own, as much as a site is given.
const OWN_QUOTA: usize = 5 * 1024 * 1024;

#[derive(Default, MallocSizeOf)]
struct OwnStorage {
    items: BTreeMap<String, String>,
    /// The bytes of the keys and values.
    bytes: usize,
}

impl OwnStorage {
    /// Whether it is kept: not if it does not fit.
    fn set(&mut self, name: String, value: String) -> bool {
        let old = self
            .items
            .get(&name)
            .map_or(0, |old| name.len() + old.len());
        let bytes = self.bytes - old + name.len() + value.len();
        if bytes > OWN_QUOTA {
            return false;
        }
        self.bytes = bytes;
        self.items.insert(name, value);
        true
    }

    fn remove(&mut self, name: &str) {
        if let Some(old) = self.items.remove(name) {
            self.bytes -= name.len() + old.len();
        }
    }
}

impl Storage {
    fn new_inherited(storage_type: WebStorageType, is_embedded: bool) -> Storage {
        Storage {
            reflector_: Reflector::new(),
            storage_type,
            own: is_embedded.then(Default::default),
        }
    }

    pub(crate) fn new(
        cx: &mut JSContext,
        global: &Window,
        storage_type: WebStorageType,
    ) -> DomRoot<Storage> {
        let is_embedded = global.as_global_scope().is_embedded();
        reflect_dom_object(
            cx,
            Box::new(Storage::new_inherited(storage_type, is_embedded)),
            global,
        )
    }

    fn webview_id(&self) -> WebViewId {
        self.global().as_window().window_proxy().webview_id()
    }

    fn get_url(&self) -> ServoUrl {
        self.global().get_url()
    }

    fn get_immutable_origin(&self) -> ImmutableOrigin {
        self.global().origin().immutable().clone()
    }

    fn send_storage_msg(&self, msg: WebStorageThreadMsg) -> SendResult {
        GenericSend::send(self.global().storage_threads(), msg)
    }
}

impl StorageMethods<crate::DomTypeHolder> for Storage {
    /// <https://html.spec.whatwg.org/multipage/#dom-storage-length>
    fn Length(&self) -> u32 {
        if let Some(own) = &self.own {
            return own.borrow().items.len() as u32;
        }
        let (sender, receiver) =
            generic_channel::channel(self.global().time_profiler_chan().clone()).unwrap();

        self.send_storage_msg(WebStorageThreadMsg::Length(
            sender,
            self.storage_type,
            self.webview_id(),
            self.get_immutable_origin(),
        ))
        .unwrap();
        receiver.recv().unwrap() as u32
    }

    /// <https://html.spec.whatwg.org/multipage/#dom-storage-key>
    fn Key(&self, index: u32) -> Option<DOMString> {
        if let Some(own) = &self.own {
            let own = own.borrow();
            let key = own.items.keys().nth(index as usize);
            return key.cloned().map(DOMString::from);
        }
        let (sender, receiver) =
            generic_channel::channel(self.global().time_profiler_chan().clone()).unwrap();

        self.send_storage_msg(WebStorageThreadMsg::Key(
            sender,
            self.storage_type,
            self.webview_id(),
            self.get_immutable_origin(),
            index,
        ))
        .unwrap();
        receiver.recv().unwrap().map(DOMString::from)
    }

    /// <https://html.spec.whatwg.org/multipage/#dom-storage-getitem>
    fn GetItem(&self, name: DOMString) -> Option<DOMString> {
        if let Some(own) = &self.own {
            let value = own.borrow().items.get(&String::from(name)).cloned();
            return value.map(DOMString::from);
        }
        let (sender, receiver) =
            generic_channel::channel(self.global().time_profiler_chan().clone()).unwrap();
        let name = String::from(name);

        let msg = WebStorageThreadMsg::GetItem(
            sender,
            self.storage_type,
            self.webview_id(),
            self.get_immutable_origin(),
            name,
        );
        self.send_storage_msg(msg).unwrap();
        receiver.recv().unwrap().map(DOMString::from)
    }

    /// <https://html.spec.whatwg.org/multipage/#dom-storage-setitem>
    fn SetItem(&self, name: DOMString, value: DOMString) -> ErrorResult {
        if let Some(own) = &self.own {
            return match own.borrow_mut().set(name.into(), value.into()) {
                true => Ok(()),
                false => Err(Error::QuotaExceeded {
                    quota: None,
                    requested: None,
                }),
            };
        }
        let (sender, receiver) =
            generic_channel::channel(self.global().time_profiler_chan().clone()).unwrap();
        let name = String::from(name);
        let value = String::from(value);

        let msg = WebStorageThreadMsg::SetItem(
            sender,
            self.storage_type,
            self.webview_id(),
            self.get_immutable_origin(),
            name.clone(),
            value.clone(),
        );
        self.send_storage_msg(msg).unwrap();
        match receiver.recv().unwrap() {
            Err(_) => Err(Error::QuotaExceeded {
                quota: None,
                requested: None,
            }),
            Ok((changed, old_value)) => {
                if changed {
                    self.broadcast_change_notification(Some(name), old_value, Some(value));
                }
                Ok(())
            },
        }
    }

    /// <https://html.spec.whatwg.org/multipage/#dom-storage-removeitem>
    fn RemoveItem(&self, name: DOMString) {
        if let Some(own) = &self.own {
            own.borrow_mut().remove(&String::from(name));
            return;
        }
        let (sender, receiver) =
            generic_channel::channel(self.global().time_profiler_chan().clone()).unwrap();
        let name = String::from(name);

        let msg = WebStorageThreadMsg::RemoveItem(
            sender,
            self.storage_type,
            self.webview_id(),
            self.get_immutable_origin(),
            name.clone(),
        );
        self.send_storage_msg(msg).unwrap();
        if let Some(old_value) = receiver.recv().unwrap() {
            self.broadcast_change_notification(Some(name), Some(old_value), None);
        }
    }

    /// <https://html.spec.whatwg.org/multipage/#dom-storage-clear>
    fn Clear(&self) {
        if let Some(own) = &self.own {
            *own.borrow_mut() = OwnStorage::default();
            return;
        }
        let (sender, receiver) =
            generic_channel::channel(self.global().time_profiler_chan().clone()).unwrap();

        self.send_storage_msg(WebStorageThreadMsg::Clear(
            sender,
            self.storage_type,
            self.webview_id(),
            self.get_immutable_origin(),
        ))
        .unwrap();
        if receiver.recv().unwrap() {
            self.broadcast_change_notification(None, None, None);
        }
    }

    /// <https://html.spec.whatwg.org/multipage/#the-storage-interface:supported-property-names>
    fn SupportedPropertyNames(&self, _: &NoGC) -> Vec<DOMString> {
        if let Some(own) = &self.own {
            let own = own.borrow();
            return own.items.keys().cloned().map(DOMString::from).collect();
        }
        let time_profiler = self.global().time_profiler_chan().clone();
        let (sender, receiver) = generic_channel::channel(time_profiler).unwrap();

        self.send_storage_msg(WebStorageThreadMsg::Keys(
            sender,
            self.storage_type,
            self.webview_id(),
            self.get_immutable_origin(),
        ))
        .unwrap();
        receiver
            .recv()
            .unwrap()
            .into_iter()
            .map(DOMString::from)
            .collect()
    }

    // check-tidy: no specs after this line
    fn NamedGetter(&self, name: DOMString) -> Option<DOMString> {
        self.GetItem(name)
    }

    fn NamedSetter(&self, name: DOMString, value: DOMString) -> ErrorResult {
        self.SetItem(name, value)
    }

    fn NamedDeleter(&self, name: DOMString) {
        self.RemoveItem(name);
    }
}

impl Storage {
    /// <https://html.spec.whatwg.org/multipage/#send-a-storage-notification>
    fn broadcast_change_notification(
        &self,
        key: Option<String>,
        old_value: Option<String>,
        new_value: Option<String>,
    ) {
        let storage = self.storage_type;
        let url = self.get_url();
        let msg = ScriptToConstellationMessage::BroadcastStorageEvent(
            storage, url, key, old_value, new_value,
        );
        self.global()
            .script_to_constellation_chan()
            .send(msg)
            .unwrap();
    }

    /// <https://html.spec.whatwg.org/multipage/#send-a-storage-notification>
    pub(crate) fn queue_storage_event(
        &self,
        url: ServoUrl,
        key: Option<String>,
        old_value: Option<String>,
        new_value: Option<String>,
    ) {
        let global = self.global();
        let this = Trusted::new(self);
        global.task_manager().dom_manipulation_task_source().queue(
            task!(send_storage_notification: move |cx| {
                let this = this.root();
                let global = this.global();
                let event = StorageEvent::new(
                    cx,
                    global.as_window(),
                    atom!("storage"),
                    EventBubbles::DoesNotBubble,
                    EventCancelable::NotCancelable,
                    key.map(DOMString::from),
                    old_value.map(DOMString::from),
                    new_value.map(DOMString::from),
                    DOMString::from(url.into_string()),
                    Some(&this),
                );
                event.upcast::<Event>().fire(cx, global.upcast());
            }),
        );
    }
}
