/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::mem::ManuallyDrop;
use std::sync::Mutex;
#[cfg(feature = "spidermonkey")]
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::Duration;

use js::rust::{JSEngine, JSEngineHandle};

static JS_ENGINE: Mutex<Option<JSEngineHandle>> = Mutex::new(None);

pub(crate) fn current_js_engine_handle() -> JSEngineHandle {
    JS_ENGINE.lock().unwrap().as_ref().unwrap().clone()
}

/// The runtimes that are being made or are in use.
#[cfg(feature = "spidermonkey")]
static RUNTIMES: AtomicUsize = AtomicUsize::new(0);
/// The runtimes that were left by a thread that ended by a panic (issue #1816). Their handles to
/// the engine are never given back, so `JSEngine` is not dropped once there is one.
#[cfg(feature = "spidermonkey")]
static RUNTIMES_LEFT: AtomicUsize = AtomicUsize::new(0);
/// The runtimes that a thread that ended by a panic destroyed, because enough were left.
#[cfg(feature = "spidermonkey")]
static RUNTIMES_DESTROYED_BY_A_PANIC: AtomicUsize = AtomicUsize::new(0);

/// A runtime in the count that the end of the engine waits for. Made before the runtime takes its
/// handle to the engine, and dropped after the runtime is destroyed or left, or was not made.
#[cfg(feature = "spidermonkey")]
pub struct CountedRuntime(());

#[cfg(feature = "spidermonkey")]
impl CountedRuntime {
    pub fn count() -> Self {
        RUNTIMES.fetch_add(1, Ordering::SeqCst);
        Self(())
    }

    /// The handle for a runtime that has no parent. Only a counted runtime gets one.
    pub fn engine_handle(&self) -> JSEngineHandle {
        current_js_engine_handle()
    }
}

#[cfg(feature = "spidermonkey")]
impl Drop for CountedRuntime {
    fn drop(&mut self) {
        RUNTIMES.fetch_sub(1, Ordering::SeqCst);
    }
}

/// For a runtime whose thread panics: whether it is to be left, not destroyed. `needed` is how
/// many runtimes that leaves: this one, and those that must then be left with it. At most `max`
/// are left in a process, for what a left runtime holds is not given back before the process ends.
#[cfg(feature = "spidermonkey")]
pub fn leave_runtime(needed: u64, max: u64) -> bool {
    let mut count = RUNTIMES_LEFT.load(Ordering::SeqCst);
    while count as u64 + needed <= max {
        let more = count + needed as usize;
        match RUNTIMES_LEFT.compare_exchange(count, more, Ordering::SeqCst, Ordering::SeqCst) {
            Ok(_) => return true,
            Err(now) => count = now,
        }
    }
    RUNTIMES_DESTROYED_BY_A_PANIC.fetch_add(1, Ordering::SeqCst);
    false
}

/// How many runtimes of threads that panicked were left, and how many were destroyed.
#[cfg(feature = "spidermonkey")]
pub(crate) fn runtimes_of_panicked_threads() -> (usize, usize) {
    (
        RUNTIMES_LEFT.load(Ordering::SeqCst),
        RUNTIMES_DESTROYED_BY_A_PANIC.load(Ordering::SeqCst),
    )
}

pub struct JSEngineSetup(ManuallyDrop<JSEngine>);

impl Default for JSEngineSetup {
    fn default() -> Self {
        let engine = JSEngine::init().unwrap();
        *JS_ENGINE.lock().unwrap() = Some(engine.handle());
        Self(ManuallyDrop::new(engine))
    }
}

impl Drop for JSEngineSetup {
    #[expect(unsafe_code)]
    fn drop(&mut self) {
        *JS_ENGINE.lock().unwrap() = None;

        while !self.0.can_shutdown() {
            #[cfg(feature = "spidermonkey")]
            if RUNTIMES_LEFT.load(Ordering::SeqCst) > 0 && RUNTIMES.load(Ordering::SeqCst) == 0 {
                // The engine's handle is never given back, so `JSEngine` cannot be dropped. The
                // engine must be shut down all the same: without that the end of the process
                // destroys a lock that the helper threads still use, and crashes. SpiderMonkey
                // allows the call while a runtime is left.
                // SAFETY: the engine was initialized, no runtime is in use any more, and this
                // is the only place that shuts the engine down when a runtime was left.
                unsafe { js::jsapi::JS_ShutDown() };
                return;
            }
            thread::sleep(Duration::from_millis(50));
        }
        // SAFETY: this is the only place that drops the engine, and it is not used again.
        unsafe { ManuallyDrop::drop(&mut self.0) };
    }
}
