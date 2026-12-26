/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use dom_struct::dom_struct;
use js::context::JSContext;
use js::jsapi::{Heap, JSObject};
use js::rust::HandleObject;
use js::wasm;
use script_bindings::reflector::{DomObject, Reflector, reflect_dom_object_with_proto};

use crate::dom::bindings::codegen::Bindings::WebAssemblyBinding::{TagMethods, TagType};
use crate::dom::bindings::error::{Error, Fallible};
use crate::dom::bindings::root::DomRoot;
use crate::dom::global::value_kind;
use crate::dom::globalscope::GlobalScope;

/// <https://webassembly.github.io/spec/js-api/#tags>
#[dom_struct]
pub(crate) struct Tag {
    reflector_: Reflector,
    /// What `js::wasm` knows the tag by.
    #[ignore_malloc_size_of = "the engine's heap"]
    handle: Heap<*mut JSObject>,
}

impl Tag {
    /// The `Tag` of a handle of `js::wasm`, which it is told about.
    pub(crate) fn new(
        cx: &mut JSContext,
        global: &GlobalScope,
        proto: Option<HandleObject>,
        handle: *mut JSObject,
    ) -> DomRoot<Tag> {
        js::rooted!(&in(cx) let handle = handle);
        let tag = reflect_dom_object_with_proto(
            cx,
            Box::new(Tag {
                reflector_: Reflector::new(),
                handle: Heap::default(),
            }),
            global,
            proto,
        );
        tag.handle.set(handle.get());
        wasm::bind(handle.get(), tag.reflector().get_jsobject().get());
        tag
    }

    pub(crate) fn handle(&self) -> *mut JSObject {
        self.handle.get()
    }
}

impl TagMethods<crate::DomTypeHolder> for Tag {
    /// <https://webassembly.github.io/spec/js-api/#dom-tag-tag>
    fn Constructor(
        cx: &mut JSContext,
        global: &GlobalScope,
        proto: Option<HandleObject>,
        descriptor: &TagType,
    ) -> Fallible<DomRoot<Tag>> {
        let parameters: Vec<_> = descriptor
            .parameters
            .iter()
            .map(|parameter| value_kind(*parameter))
            .collect();
        let handle = wasm::tag_new(cx, &parameters).map_err(|()| Error::JSFailed)?;
        Ok(Tag::new(cx, global, proto, handle))
    }
}
