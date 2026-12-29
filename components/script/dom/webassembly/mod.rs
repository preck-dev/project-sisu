/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! `WebAssembly` on Boa. The engine, and everything that knows it, is `js::wasm`.

pub(crate) mod exception;
pub(crate) mod global;
pub(crate) mod instance;
pub(crate) mod memory;
pub(crate) mod module;
pub(crate) mod streaming;
pub(crate) mod table;
pub(crate) mod tag;
#[expect(clippy::module_inception, reason = "The interface name is WebAssembly")]
pub(crate) mod webassembly;

pub(crate) use self::webassembly::*;
