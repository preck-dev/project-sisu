// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The threads of a private session, and how those of the next one are made. A private session
//! ends when the last private web view is closed (`docs/design/ux/windows.md`, PV4).

use std::sync::{Arc, Mutex};

use net_traits::ResourceThreads;
use storage_traits::StorageThreads;

/// Names one private session. A private session ends when the last private web view is closed, and
/// what was asked for it does not move on to the next one: a download keeps this from its start.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PrivateSession(u64);

/// The network and storage threads of the current private session. The constellation replaces
/// them when a session ends; the embedder's managers read them here.
#[derive(Clone)]
pub struct PrivateSessionThreads(Arc<Mutex<(u64, ResourceThreads, StorageThreads)>>);

impl PrivateSessionThreads {
    pub fn new(resource_threads: ResourceThreads, storage_threads: StorageThreads) -> Self {
        Self(Arc::new(Mutex::new((0, resource_threads, storage_threads))))
    }

    /// The private session of now.
    pub fn session(&self) -> PrivateSession {
        PrivateSession(self.0.lock().expect("Lock poisoned").0)
    }

    pub fn resource_threads(&self) -> ResourceThreads {
        self.0.lock().expect("Lock poisoned").1.clone()
    }

    /// Call `send` with the network threads of now. The session does not end before `send`
    /// returns, so what it sends is read before the thread is told to leave. For a message whose
    /// answer is waited for elsewhere: `send` must not itself wait for the answer.
    pub fn send_to_resource_threads(&self, send: impl FnOnce(&ResourceThreads)) {
        send(&self.0.lock().expect("Lock poisoned").1);
    }

    /// The network threads of `session`, or `None` if it has ended.
    pub fn resource_threads_of(&self, session: PrivateSession) -> Option<ResourceThreads> {
        let current = self.0.lock().expect("Lock poisoned");
        (current.0 == session.0).then(|| current.1.clone())
    }

    pub fn storage_threads(&self) -> StorageThreads {
        self.0.lock().expect("Lock poisoned").2.clone()
    }

    pub(crate) fn replace(
        &self,
        session: u64,
        resource_threads: ResourceThreads,
        storage_threads: StorageThreads,
    ) {
        *self.0.lock().expect("Lock poisoned") = (session, resource_threads, storage_threads);
    }
}

/// Starts the threads of a new private session, with nothing stored. The number is that of the
/// session. `None` if they cannot all be started; then none of them is left running.
pub type NewPrivateSessionThreads =
    Box<dyn FnMut(u64) -> Option<(ResourceThreads, StorageThreads)> + Send>;

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::sync::mpsc::channel;
    use std::thread;
    use std::time::Duration;

    use servo_base::generic_channel;

    use super::*;

    fn threads() -> (ResourceThreads, StorageThreads) {
        (
            ResourceThreads::new(generic_channel::channel().unwrap().0),
            StorageThreads::new(
                generic_channel::channel().unwrap().0,
                generic_channel::channel().unwrap().0,
                generic_channel::channel().unwrap().0,
                generic_channel::channel().unwrap().0,
            ),
        )
    }

    #[test]
    fn test_a_session_does_not_end_while_its_threads_are_sent_to() {
        let (resource_threads, storage_threads) = threads();
        let session_threads = PrivateSessionThreads::new(resource_threads, storage_threads);
        let (replaced, was_replaced) = channel();
        let mut end = None;
        session_threads.send_to_resource_threads(|_| {
            let other = session_threads.clone();
            end = Some(thread::spawn(move || {
                let (resource_threads, storage_threads) = threads();
                other.replace(1, resource_threads, storage_threads);
                replaced.send(()).unwrap();
            }));
            let early = was_replaced.recv_timeout(Duration::from_millis(500));
            assert!(early.is_err(), "it ended during a send");
        });
        end.unwrap().join().unwrap();
        assert_eq!(session_threads.session(), PrivateSession(1));
    }
}
