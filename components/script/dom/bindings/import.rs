/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

pub(crate) mod base {
    #[cfg(feature = "spidermonkey")]
    pub(crate) use std::ptr;
    pub(crate) use std::rc::Rc;

    pub(crate) use js::context::JSContext;
    #[expect(unused_imports)]
    pub(crate) use js::realm::CurrentRealm;
    pub(crate) use js::rust::{HandleObject, MutableHandleObject};
}

pub(crate) mod module {
    #[cfg(feature = "spidermonkey")]
    pub(crate) use script_bindings::codegen::PrototypeList;
    #[cfg(feature = "spidermonkey")]
    pub(crate) use script_bindings::conversions::IDLInterface;
    #[cfg(feature = "spidermonkey")]
    pub(crate) use script_bindings::reflector::Reflector;
    pub(crate) use script_bindings::reflector::{
        DomObjectIteratorWrap, DomObjectWrap, WeakReferenceableDomObjectWrap,
    };
    #[cfg(feature = "spidermonkey")]
    pub(crate) use script_bindings::utils::DOMClass;

    pub(crate) use super::base::*;
    pub(crate) use crate::dom::bindings::iterable::IterableIterator;
    pub(crate) use crate::dom::bindings::root::{Dom, Root};
    pub(crate) use crate::dom::bindings::weakref::WeakReferenceable;
}
