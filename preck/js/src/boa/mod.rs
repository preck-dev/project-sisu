// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The names of `mozjs`, on top of Boa.
//!
//! This is the first slice of the stand-in (issue 39; the plan in `docs/design/boa-swap.md`,
//! section 3). The module paths are those of `mozjs` 0.28, so that a file that uses only the
//! names offered here compiles against either engine. What is offered, and where it behaves
//! differently, is listed in `docs/design/boa-swap/stand-in-slice-1.md`.

#![allow(non_snake_case, non_upper_case_globals, non_camel_case_types)]

pub mod context;
pub mod conversions;
// `Gc::from_ref`, which the handles are built on, is offered on 64-bit targets only.
#[cfg(target_pointer_width = "64")]
pub mod dom;
pub mod error;
pub mod gc;
pub mod glue;
pub mod interop;
pub mod intl;
pub mod jobs;
pub mod jsapi;
pub mod jsval;
pub mod kept_scripts;
pub mod modules;
pub mod panic;
pub mod realm;
pub mod rust;
pub mod structured_clone;
pub mod typedarray;

// WebAssembly on Wasmtime, on top of the DOM's objects: 64-bit targets only, as they are.
#[cfg(target_pointer_width = "64")]
pub mod wasm;

mod buffers;
mod callbacks;
mod collections;
mod custom;
mod object;
mod roots;
mod script;
mod value;

// The names that `mozjs` has at the root of `js` (`js::JSCLASS_IS_GLOBAL`), from the modules of the issues of
// milestone 4 (decision D4 of `docs/design/boa-swap/milestone-4.md`).
pub use self::script::globals::root::*;
