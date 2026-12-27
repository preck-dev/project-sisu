// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A backend that has its media process started when it is needed (issue #460): at the first
//! player, again after a process is lost, and with an error where none can be started.

mod common;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use common::*;
use ipc_channel::ipc::{self, IpcReceiver, IpcSender};
use preck_media::{Channels, FromMedia, RemoteBackend, Starter, Timeouts, ToMedia};
use servo_media::{Backend, ClientContextId};
use servo_media_dummy::DummyBackend;
use servo_media_player::{PlayerEvent, StreamType};

/// Gives what the test hands it, one for each start.
struct Handed {
    next: Mutex<Receiver<Option<Channels>>>,
    starts: AtomicUsize,
    /// The number of starts there were when each process was said to be lost.
    lost: Mutex<Vec<usize>>,
    /// The page of each start.
    pages: Mutex<Vec<ClientContextId>>,
}

impl Starter for Handed {
    fn start(&self, page: ClientContextId) -> Option<Channels> {
        self.pages.lock().unwrap().push(page);
        self.starts.fetch_add(1, Ordering::SeqCst);
        self.next.lock().unwrap().recv().ok().flatten()
    }

    fn lost(&self, _: ClientContextId) {
        let starts = self.starts.load(Ordering::SeqCst);
        self.lost.lock().unwrap().push(starts);
    }
}

fn backend(timeouts: Timeouts) -> (RemoteBackend, Arc<Handed>, Sender<Option<Channels>>) {
    let (hand, next) = mpsc::channel();
    let starter = Arc::new(Handed {
        next: Mutex::new(next),
        starts: Default::default(),
        lost: Default::default(),
        pages: Default::default(),
    });
    let backend =
        RemoteBackend::starting(starter.clone(), types(), Box::new(DummyBackend), timeouts);
    (backend, starter, hand)
}

/// A media process that the test plays itself: the backend's two ends, what it is told, and where
/// it answers.
fn silent() -> (Channels, IpcReceiver<ToMedia>, IpcSender<FromMedia>) {
    let (to_media, from_content) = ipc::channel().unwrap();
    let (to_content, from_media) = ipc::channel().unwrap();
    ((to_media, from_media), from_content, to_content)
}

fn is_create(message: ToMedia) -> bool {
    matches!(message, ToMedia::Create { .. })
}

#[test]
fn a_process_is_started_at_the_first_player_and_again_after_it_is_lost() {
    let (backend, starter, hand) = backend(patient());
    assert_eq!(starter.starts.load(Ordering::SeqCst), 0);

    // The player is made and used before the process is there, without a wait.
    let first = Element::new(&backend, 1, StreamType::Seekable);
    first.player.lock().unwrap().play().unwrap();
    let (channels, from_content, to_content) = silent();
    hand.send(Some(channels)).unwrap();
    assert!(is_create(from_content.try_recv_timeout(PATIENCE).unwrap()));
    assert!(matches!(
        from_content.try_recv_timeout(PATIENCE),
        Ok(ToMedia::Play { .. })
    ));
    let second = Element::new(&backend, 1, StreamType::Seekable);
    assert_eq!(starter.starts.load(Ordering::SeqCst), 1);

    // The process ends.
    drop((from_content, to_content));
    first.wait_for_error();
    second.wait_for_error();
    assert_eq!(*starter.lost.lock().unwrap(), [1]);

    let third = Element::new(&backend, 1, StreamType::Seekable);
    let (channels, from_content, _to_content) = silent();
    hand.send(Some(channels)).unwrap();
    assert!(is_create(from_content.try_recv_timeout(PATIENCE).unwrap()));
    assert_eq!(starter.starts.load(Ordering::SeqCst), 2);
    assert!(third.player.lock().unwrap().play().is_ok());
    assert!(
        !third
            .events
            .try_iter()
            .any(|event| matches!(event, PlayerEvent::Error(_)))
    );
}

#[test]
fn a_process_that_cannot_be_started_is_an_error_and_not_one_that_is_lost() {
    let (backend, starter, hand) = backend(patient());
    let first = Element::new(&backend, 1, StreamType::Seekable);
    hand.send(None).unwrap();
    first.wait_for_error();
    assert!(starter.lost.lock().unwrap().is_empty());
    // The next player tries again.
    let second = Element::new(&backend, 1, StreamType::Seekable);
    hand.send(None).unwrap();
    second.wait_for_error();
    assert_eq!(starter.starts.load(Ordering::SeqCst), 2);
}

/// Each page has a media process, and so a pipe for its sound, of its own.
#[test]
fn each_page_has_a_media_process_of_its_own() {
    let (backend, starter, hand) = backend(patient());
    let _first = Element::new(&backend, 1, StreamType::Seekable);
    let (channels, from_first, _to_content) = silent();
    hand.send(Some(channels)).unwrap();
    assert!(is_create(from_first.try_recv_timeout(PATIENCE).unwrap()));

    let _other = Element::new(&backend, 2, StreamType::Seekable);
    let (channels, from_other, _to_other) = silent();
    hand.send(Some(channels)).unwrap();
    assert!(is_create(from_other.try_recv_timeout(PATIENCE).unwrap()));

    let _second = Element::new(&backend, 1, StreamType::Seekable);
    assert!(is_create(from_first.try_recv_timeout(PATIENCE).unwrap()));
    assert_eq!(starter.starts.load(Ordering::SeqCst), 2);
    let pages = starter.pages.lock().unwrap();
    assert_ne!(pages[0], pages[1]);
}

/// The documents of a page share its media process, and each is suspended alone.
#[test]
fn a_document_of_a_page_is_suspended_alone() {
    let (backend, starter, hand) = backend(patient());
    let first = Element::of_page(&backend, 1, 2, StreamType::Seekable);
    let second = Element::of_page(&backend, 1, 3, StreamType::Seekable);
    let (channels, from_content, _to_content) = silent();
    hand.send(Some(channels)).unwrap();
    first.player.lock().unwrap().play().unwrap();
    second.player.lock().unwrap().play().unwrap();

    backend.suspend(&ClientContextId::build(2, 1));
    // The last thing said, so that all before it has come when it does.
    second.player.lock().unwrap().stop().unwrap();
    let mut paused = 0;
    loop {
        match from_content.try_recv_timeout(PATIENCE).unwrap() {
            ToMedia::Pause { .. } => paused += 1,
            ToMedia::Stop { .. } => break,
            _ => {},
        }
    }
    assert_eq!(paused, 1);
    assert!(first.player.lock().unwrap().paused());
    assert_eq!(starter.starts.load(Ordering::SeqCst), 1);
}

/// A page that is closed makes no player that would replace its lost connection. It is dropped
/// when another page needs one, with its threads: the writer's end of the channel closes.
#[test]
fn a_lost_connection_of_a_page_is_not_kept() {
    let (backend, starter, hand) = backend(patient());
    let first = Element::new(&backend, 1, StreamType::Seekable);
    let (channels, from_first, to_content) = silent();
    hand.send(Some(channels)).unwrap();
    assert!(is_create(from_first.try_recv_timeout(PATIENCE).unwrap()));
    drop(to_content);
    first.wait_for_error();
    drop(first);

    let _other = Element::new(&backend, 2, StreamType::Seekable);
    hand.send(None).unwrap();
    until("the end of the lost connection", || {
        matches!(
            from_first.try_recv(),
            Err(ipc_channel::TryRecvError::IpcError(_))
        )
    });
    assert_eq!(starter.starts.load(Ordering::SeqCst), 2);
}

#[test]
fn the_time_of_a_start_is_not_time_without_an_answer() {
    let (backend, starter, hand) = backend(Timeouts {
        ping_every: Duration::from_millis(10),
        answer_within: Duration::from_millis(50),
    });
    let element = Element::new(&backend, 1, StreamType::Seekable);
    thread::sleep(Duration::from_millis(300));
    assert!(element.events.try_recv().is_err());

    // Once it is there it has to answer, and one that does not is reported.
    let (channels, _from_content, _to_content) = silent();
    hand.send(Some(channels)).unwrap();
    element.wait_for_error();
    assert_eq!(*starter.lost.lock().unwrap(), [1]);
}
