// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use script::JSEngineSetup;
use script::test::engine::{CountedRuntime, leave_runtime};

/// Issue #1816: with a runtime left, the engine is still not shut down while another thread has
/// its handle and has not made its context yet.
#[test]
fn the_engine_is_not_shut_down_under_a_runtime_that_is_being_made() {
    let setup = JSEngineSetup::default();

    // The runtime of a thread that panicked: its handle is never given back.
    let left = CountedRuntime::count();
    std::mem::forget(left.engine_handle());
    assert!(!leave_runtime(2, 1), "both or none");
    assert!(leave_runtime(1, 1));
    assert!(!leave_runtime(1, 1), "no more than the limit are left");
    drop(left);

    // One that another thread is making.
    let being_made = CountedRuntime::count();
    let handle = being_made.engine_handle();
    static RELEASED: AtomicBool = AtomicBool::new(false);
    let maker = thread::spawn(move || {
        thread::sleep(Duration::from_millis(500));
        RELEASED.store(true, Ordering::SeqCst);
        drop(handle);
        drop(being_made);
    });

    drop(setup);
    assert!(RELEASED.load(Ordering::SeqCst), "shut down too early");
    maker.join().unwrap();
}
