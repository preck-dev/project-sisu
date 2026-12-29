// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Runs the engine with no window, driven by scripts.
//!
//! The engine is run through servoshell, Servo's own test shell, started with `--headless`
//! and its WebDriver server. This crate does not change servoshell. It starts one servoshell per
//! run, in a profile that is thrown away at the end of the run, talks to it over WebDriver, and
//! returns a screenshot and the text of the page.
//!
//! * [`load::load_page`] is the one-call entry point: URL in, screenshot and text out.
//! * [`shell::Shell`] starts and stops an isolated servoshell.
//! * [`webdriver::Client`] is a small WebDriver client (new session, navigate, find an
//!   element, read it, run a script, take a screenshot, close the session).
//! * [`smoke`] runs the smoke test over a directory of test pages.

pub mod error;
pub mod expect;
pub mod http;
pub mod licences;
pub mod load;
pub mod server;
pub mod shell;
pub mod signal;
pub mod smoke;
mod unending;
// Only the heavy checks watch a load, and they run on Linux.
#[cfg(any(target_os = "linux", test))]
mod watch;
pub mod webdriver;
// The written list of the handles of a content process, and how a process's handles are asked
// for: the same files as `preck-process`'s tests use (issue #945).
#[cfg(windows)]
#[path = "../../process/test-support/windows_handle_list.rs"]
mod windows_handle_list;
#[cfg(windows)]
#[path = "../../process/test-support/windows_handles.rs"]
mod windows_handles;

pub use error::{Error, Result};
