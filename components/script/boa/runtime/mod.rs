// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The runtime of the script thread on Boa (issue 4 of `docs/design/boa-swap/milestone-4.md`): the Boa versions
//! of `runtime/script_runtime.rs` and `runtime/job_queue.rs`, whose own files keep SpiderMonkey's text.

pub(crate) mod finalization_registry;
pub(crate) mod job_queue;
pub(crate) mod kept_scripts;
pub(crate) mod script_runtime;
