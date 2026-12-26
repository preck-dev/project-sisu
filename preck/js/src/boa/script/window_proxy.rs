// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Names of `mozjs` for issue 6 of `docs/design/boa-swap/milestone-4.md` (`WindowProxy`). Each submodule is re-exported, with a glob, by the module of `js` of the same name
//! (decision D4), so a name added here is found at the path that `mozjs` gives it.
//!
//! **Empty on purpose.** Issue 6 adds no name of `mozjs`: SpiderMonkey's `WindowProxy` is a proxy (`NewWindowProxy`,
//! `SetWindowProxy`, `JS_TransplantObject` and the traps of `js::glue`), which Boa has no counterpart for. The
//! object that stands in for it is `js::dom`'s
//! (`window_proxy_object`, `window_proxy_target`, `set_window_proxy_target`, `reflect_as_window_global`:
//! `preck/js/src/boa/dom/window_proxy.rs`), because it is made with the realm and is a DOM object's wrapper, which
//! is what `js::dom` holds; none of them has a name in `mozjs` to be found at.

/// Re-exported by `js::jsapi`.
pub mod jsapi {}
/// Re-exported by `js::rust::wrappers2`.
pub mod wrappers2 {}
/// Re-exported by `js::glue`.
pub mod glue {}
/// Re-exported by `js::jsval`.
pub mod jsval {}
/// Re-exported by `js::rust`.
pub mod rust {}
/// Re-exported by `js::gc`.
pub mod gc {}
