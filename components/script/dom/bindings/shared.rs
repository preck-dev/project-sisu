// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A pointer with several owners to values that the collector has to see.
//!
//! What has more than one owner and holds a `Heap`, a `Dom` or a `TracedPromise` is a [`Shared`], not an `Rc`.
//! On SpiderMonkey the two are the same: tracing marks what each owner reaches. Boa instead counts the handles
//! that its collector finds, so an `Rc` with more than one owner reports nothing (`js::gc::Shared` says why),
//! what it holds counts as held from outside, and whatever that reaches is never freed: an open pipe kept its
//! window alive (issue #1875).

#[cfg(feature = "boa")]
pub(crate) use js::gc::Shared;

#[cfg(feature = "spidermonkey")]
pub(crate) type Shared<T> = std::rc::Rc<T>;
