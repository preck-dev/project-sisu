// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The Boa versions of `dom/window/windowproxy.rs`, `window_named_properties.rs` and
//! `event_loop/script_window_proxies.rs`: issue 6 of `docs/design/boa-swap/milestone-4.md`.
//!
//! Nothing is here. The Boa items of issue 6 are short (`WindowProxy::new`, `set_window`, the three traits of
//! `js::dom`) and stay in `windowproxy.rs` and `window_named_properties.rs`, each beside the
//! SpiderMonkey item it replaces (decision D5), under `#[cfg(not(feature = "spidermonkey"))]`; the SpiderMonkey text
//! is gated with `#[cfg(feature = "spidermonkey")]`. `script_window_proxies.rs` builds on Boa as it is. Its
//! files are the only ones that edit this directory.
