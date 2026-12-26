/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The principals of a realm: the origin that script of the realm runs for.
//!
//! On SpiderMonkey they are a `JSPrincipals` that the engine keeps for the realm (`SetRealmPrincipals`) and calls
//! back into (`subsumes`, in `script`). **On Boa** they are a value in the realm's host data
//! (`js::dom::set_world_principals`; issue 5 of `docs/design/boa-swap/milestone-4.md`): [`ServoJSPrincipals`] is a
//! shared handle to the origin, [`set_realm_principals`] puts one in the current realm and [`realm_principals`]
//! reads it back. The realm drops it with the realm, so nothing has to count references or free the value, and
//! Boa has no engine callback that asks for it (the checks that read principals across realms are the host's,
//! `boa/window_access.rs`, and writing them into a structured clone is 6d's).

#[cfg(feature = "spidermonkey")]
use std::marker::PhantomData;
#[cfg(feature = "spidermonkey")]
use std::mem::ManuallyDrop;
#[cfg(feature = "spidermonkey")]
use std::ops::Deref;
#[cfg(feature = "spidermonkey")]
use std::ptr::NonNull;
#[cfg(not(feature = "spidermonkey"))]
use std::rc::Rc;

#[cfg(not(feature = "spidermonkey"))]
use js::dom::{ContextAccess, set_world_principals, world_principals};
#[cfg(feature = "spidermonkey")]
use js::glue::{CreateRustJSPrincipals, GetRustJSPrincipalsPrivate};
#[cfg(feature = "spidermonkey")]
use js::jsapi::{JS_DropPrincipals, JS_HoldPrincipals, JSPrincipals};
#[cfg(feature = "spidermonkey")]
use js::rust::Runtime;
use servo_url::MutableOrigin;

use crate::DomTypes;
#[cfg(feature = "spidermonkey")]
use crate::interfaces::DomHelpers;

/// An owned reference to Servo's `JSPrincipals` instance.
#[cfg(feature = "spidermonkey")]
#[repr(transparent)]
pub struct ServoJSPrincipals(NonNull<JSPrincipals>);

#[cfg(feature = "spidermonkey")]
impl ServoJSPrincipals {
    /// Crate a new [`ServoJSPrincipals`] with the given [`MutableOrigin`]. Note that the
    /// resulting value will hold a **shared** mutable reference to `origin`, so any changes to
    /// `origin`'s `host` will be reflected in the return value's internal state.
    pub fn new<D: DomTypes>(origin: &MutableOrigin) -> Self {
        unsafe {
            let private: Box<MutableOrigin> = Box::new(origin.clone());
            let raw = CreateRustJSPrincipals(
                <D as DomHelpers<D>>::principals_callbacks(),
                Box::into_raw(private) as _,
            );
            // The created `JSPrincipals` object has an initial reference
            // count of zero, so the following code will set it to one
            Self::from_raw_nonnull(NonNull::new_unchecked(raw))
        }
    }

    /// Construct `Self` from a raw `*mut JSPrincipals`, incrementing its
    /// reference count.
    ///
    /// # Safety
    /// `raw` must point to a valid JSPrincipals value.
    #[inline]
    pub unsafe fn from_raw_nonnull(raw: NonNull<JSPrincipals>) -> Self {
        unsafe { JS_HoldPrincipals(raw.as_ptr()) };
        Self(raw)
    }

    #[inline]
    pub fn origin(&self) -> MutableOrigin {
        unsafe {
            let origin = GetRustJSPrincipalsPrivate(self.0.as_ptr()) as *mut MutableOrigin;
            (*origin).clone()
        }
    }

    #[inline]
    pub fn as_raw_nonnull(&self) -> NonNull<JSPrincipals> {
        self.0
    }

    #[inline]
    pub fn as_raw(&self) -> *mut JSPrincipals {
        self.0.as_ptr()
    }
}

#[cfg(feature = "spidermonkey")]
impl Clone for ServoJSPrincipals {
    #[inline]
    fn clone(&self) -> Self {
        unsafe { Self::from_raw_nonnull(self.as_raw_nonnull()) }
    }
}

#[cfg(feature = "spidermonkey")]
impl Drop for ServoJSPrincipals {
    #[inline]
    fn drop(&mut self) {
        if let Some(cx) = Runtime::get() {
            unsafe { JS_DropPrincipals(cx.as_ptr(), self.as_raw()) };
        }
    }
}

/// A borrowed reference to Servo's `JSPrincipals` instance. Does not update the
/// reference count on creation and deletion.
#[cfg(feature = "spidermonkey")]
pub struct ServoJSPrincipalsRef<'a>(ManuallyDrop<ServoJSPrincipals>, PhantomData<&'a ()>);

#[cfg(feature = "spidermonkey")]
impl ServoJSPrincipalsRef<'_> {
    /// Construct `Self` from a raw `NonNull<JSPrincipals>`.
    ///
    /// # Safety
    ///
    /// `ServoJSPrincipalsRef` does not update the reference count of the
    /// wrapped `JSPrincipals` object. It's up to the caller to ensure the
    /// returned `ServoJSPrincipalsRef` object or any clones are not used past
    /// the lifetime of the wrapped object.
    #[inline]
    pub unsafe fn from_raw_nonnull(raw: NonNull<JSPrincipals>) -> Self {
        // Don't use `ServoJSPrincipals::from_raw_nonnull`; we don't want to
        // update the reference count
        Self(ManuallyDrop::new(ServoJSPrincipals(raw)), PhantomData)
    }

    /// Construct `Self` from a raw `*mut JSPrincipals`.
    ///
    /// # Safety
    ///
    /// The behavior is undefined if `raw` is null. See also
    /// [`Self::from_raw_nonnull`].
    #[inline]
    pub unsafe fn from_raw_unchecked(raw: *mut JSPrincipals) -> Self {
        unsafe { Self::from_raw_nonnull(NonNull::new_unchecked(raw)) }
    }
}

#[cfg(feature = "spidermonkey")]
impl Clone for ServoJSPrincipalsRef<'_> {
    #[inline]
    fn clone(&self) -> Self {
        Self(ManuallyDrop::new(ServoJSPrincipals(self.0.0)), PhantomData)
    }
}

#[cfg(feature = "spidermonkey")]
impl Deref for ServoJSPrincipalsRef<'_> {
    type Target = ServoJSPrincipals;

    #[inline]
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

/// The principals of a realm, on Boa: a shared handle to an origin. The handle shares the origin
/// (`MutableOrigin` is a handle itself), so a change to the document's origin, a `document.domain` that is set, is
/// seen through the principals that were made from it.
#[cfg(not(feature = "spidermonkey"))]
#[derive(Clone)]
pub struct ServoJSPrincipals(MutableOrigin);

#[cfg(not(feature = "spidermonkey"))]
impl ServoJSPrincipals {
    /// Makes the principals of `origin`. As on SpiderMonkey, the value holds a **shared** mutable reference to
    /// `origin`: changes to the origin's host are seen through it. The type parameter is SpiderMonkey's (it asks
    /// the embedder for its callbacks); it is kept so that a caller is written once.
    pub fn new<D: DomTypes>(origin: &MutableOrigin) -> Self {
        ServoJSPrincipals(origin.clone())
    }

    /// The origin of the principals, shared with the one they were made from.
    #[inline]
    pub fn origin(&self) -> MutableOrigin {
        self.0.clone()
    }
}

/// Makes `principals` the principals of the current realm, in place of the earlier ones: SpiderMonkey's
/// `SetRealmPrincipals`.
///
/// # Panics
/// If the current realm is not a world (`js::dom::install_world`): every realm that `create_global_object` makes is.
#[cfg(not(feature = "spidermonkey"))]
pub fn set_realm_principals(cx: &mut impl ContextAccess, principals: &ServoJSPrincipals) {
    set_world_principals(cx, Rc::new(principals.clone()));
}

/// The principals of the current realm, if it has some: SpiderMonkey's `GetRealmPrincipals`. A realm that
/// `create_global_object` made has none until [`set_realm_principals`] gives it some (`Window::init_document`).
#[cfg(not(feature = "spidermonkey"))]
pub fn realm_principals(cx: &mut impl ContextAccess) -> Option<ServoJSPrincipals> {
    world_principals::<ServoJSPrincipals>(cx).map(|principals| (*principals).clone())
}
