// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The Boa versions of the files of `script` that need one (milestone 4 of `docs/design/boa-swap.md`, broken into
//! issues in `docs/design/boa-swap/milestone-4.md`, decision D5).
//!
//! A file of `script` that needs a Boa version keeps SpiderMonkey's text and puts
//! `#[cfg(feature = "spidermonkey")]` on the items that change; the Boa items are written beside them, under
//! `#[cfg(feature = "boa")]`, in the same file when they are short, and here when they are not, in the module of
//! the area that owns the file. This module is declared once, in `lib.rs`, and gated there; the areas are
//! declared once, here, so that no issue edits `lib.rs` to start its work (an issue that needs a new area adds one
//! line below). Each area is the directory of the issue of the document that owns the files it mirrors, and holds
//! nothing until that issue does:
//!
//! | Module | Issue | Files of `script` it mirrors |
//! | --- | --- | --- |
//! | `runtime` | 4 | `engine/init.rs`, `runtime/` |
//! | `globals` | 5 | `dom/globalscope/`, `dom/window/window.rs`, `event_loop/script_thread.rs` |
//! | `window_proxy` | 6 | `dom/window/windowproxy.rs` |
//! | `scripting` | 7 | `scripting/` |
//! | `promise` | 8 | `dom/promise/`, `dom/bindings/function.rs`, the streams, the custom element registry |
//! | `bindings` | 9 | `dom/bindings/` |
//! | `isolated_world` | 2752 on GitHub | (no file: a second world beside a page, for extensions) |
//! | `test_window` | 18 | (no file: a real `Window` for the tests of the generated glue, `tests/unit/script/glue.rs`) |
//!
//! The names that these files need from `js` and that Boa lacks are in `preck/js/src/boa/script/<area>.rs`
//! (decision D4), not here.

pub(crate) mod bindings;
mod globals;
pub(crate) mod isolated_world;
pub(crate) mod promise;
pub(crate) mod runtime;
pub(crate) mod scripting;
pub(crate) mod test_window;
mod window_proxy;
