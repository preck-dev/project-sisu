// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Whether WebRender's threads still draw (#968).
//!
//! No frame is made again once the render backend or the scene builder has ended, and neither
//! says so. Both end unexpectedly only by a panic, which drops what the thread owns: the render
//! backend its notifier, the scene builder its hooks. Each of the two looks, when it is dropped,
//! whether its thread is panicking, and wakes the embedder's event loop. A call of painting that
//! runs into a closed channel before that says it too ([`DrawingWatch::guard`]). A lost graphics
//! device ends the drawing in the same way (#1416).

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use embedder_traits::EventLoopWaker;

/// Shared by a painter and the threads of its WebRender instance.
pub(crate) struct DrawingWatch {
    ended: Arc<AtomicBool>,
    /// A thread of WebRender has ended by a panic.
    lost_a_thread: Arc<AtomicBool>,
    waker: Box<dyn EventLoopWaker>,
}

impl Clone for DrawingWatch {
    fn clone(&self) -> Self {
        DrawingWatch {
            ended: self.ended.clone(),
            lost_a_thread: self.lost_a_thread.clone(),
            waker: self.waker.clone_box(),
        }
    }
}

impl DrawingWatch {
    pub(crate) fn new(waker: Box<dyn EventLoopWaker>) -> Self {
        DrawingWatch {
            ended: Arc::default(),
            lost_a_thread: Arc::default(),
            waker,
        }
    }

    pub(crate) fn has_ended(&self) -> bool {
        self.ended.load(Ordering::SeqCst)
    }

    /// Whether a thread of WebRender is known to be gone. A call that waits for its answer
    /// would not return.
    pub(crate) fn has_lost_a_thread(&self) -> bool {
        self.lost_a_thread.load(Ordering::SeqCst)
    }

    /// Wakes the embedder's event loop.
    pub(crate) fn wake(&self) {
        self.waker.wake();
    }

    pub(crate) fn end(&self) {
        if !self.ended.swap(true, Ordering::SeqCst) {
            self.waker.wake();
        }
    }

    /// For the `Drop` of what a thread of WebRender owns.
    pub(crate) fn end_if_panicking(&self) {
        if std::thread::panicking() {
            self.lost_a_thread.store(true, Ordering::SeqCst);
            self.end();
        }
    }

    /// Makes a call into WebRender, unless a thread of it has ended. WebRender panics in the
    /// caller when the thread that the call is for is gone: that is the same end.
    pub(crate) fn guard<T>(&self, call: impl FnOnce() -> T) -> Option<T> {
        if self.has_ended() {
            return None;
        }
        catch_drawing_panic(call).map_err(|()| self.end()).ok()
    }
}

/// Makes a call into WebRender that may panic, also after drawing has ended.
pub(crate) fn catch_drawing_panic<T>(call: impl FnOnce() -> T) -> Result<T, ()> {
    catch_unwind(AssertUnwindSafe(call)).map_err(|_| ())
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicUsize;

    use super::*;

    struct Count(Arc<AtomicUsize>);

    impl EventLoopWaker for Count {
        fn clone_box(&self) -> Box<dyn EventLoopWaker> {
            Box::new(Count(self.0.clone()))
        }

        fn wake(&self) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    struct Owned(DrawingWatch);

    impl Drop for Owned {
        fn drop(&mut self) {
            self.0.end_if_panicking();
        }
    }

    #[test]
    fn a_thread_that_panics_ends_drawing_and_wakes_once() {
        let wakes = Arc::new(AtomicUsize::new(0));
        let watch = DrawingWatch::new(Box::new(Count(wakes.clone())));

        // A thread that ends as it should says nothing.
        let owned = Owned(watch.clone());
        std::thread::spawn(move || drop(owned)).join().unwrap();
        assert!(!watch.has_ended());

        for _ in 0..2 {
            let owned = Owned(watch.clone());
            let thread = std::thread::spawn(move || {
                let _owned = owned;
                panic!("a thread of WebRender ends");
            });
            assert!(thread.join().is_err());
        }
        assert!(watch.has_ended());
        assert_eq!(wakes.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_call_that_panics_ends_drawing_and_no_call_is_made_after_it() {
        let wakes = Arc::new(AtomicUsize::new(0));
        let watch = DrawingWatch::new(Box::new(Count(wakes.clone())));
        assert_eq!(watch.guard(|| 1), Some(1));
        assert_eq!(
            watch.guard(|| -> u8 { panic!("the channel is closed") }),
            None
        );
        assert!(watch.has_ended());
        assert_eq!(
            watch.guard(|| -> u8 { unreachable!("no call is made") }),
            None
        );
        assert_eq!(wakes.load(Ordering::SeqCst), 1);
    }
}
