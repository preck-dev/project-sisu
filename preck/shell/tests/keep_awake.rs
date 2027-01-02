// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the window asks of a Linux desktop to keep the screen on (issue #1152), against a
//! screen saver that stands in, on a message bus of the test's own. It needs `dbus-daemon`.

#![cfg(target_os = "linux")]

use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use preck_shell::keep_awake;
use servo::WakeLockType;
use zbus::connection::Builder;

struct Bus(Child);

impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[derive(Clone, Default)]
struct Saver(Arc<Mutex<Vec<String>>>);

#[zbus::interface(name = "org.freedesktop.ScreenSaver")]
impl Saver {
    fn inhibit(&self, application: String, _reason: String) -> u32 {
        self.0
            .lock()
            .unwrap()
            .push(format!("Inhibit {application}"));
        7
    }

    fn un_inhibit(&self, cookie: u32) {
        self.0.lock().unwrap().push(format!("UnInhibit {cookie}"));
    }
}

fn wait_for(saver: &Saver, expected: &str) {
    let started = Instant::now();
    loop {
        let asked = saver.0.lock().unwrap().join(", ");
        if asked == expected {
            return;
        }
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "asked {asked:?}, not {expected:?}"
        );
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn the_screen_saver_is_held_off_while_a_lock_is_held() {
    let mut bus = Bus(Command::new("dbus-daemon")
        .args(["--session", "--nofork", "--print-address=1"])
        .stdout(Stdio::piped())
        .spawn()
        .expect("dbus-daemon starts"));
    let mut address = String::new();
    BufReader::new(bus.0.stdout.take().unwrap())
        .read_line(&mut address)
        .expect("the bus says its address");
    let connect = || {
        zbus::block_on(Builder::address(address.trim()).build()).expect("a connection to the bus")
    };

    // A desktop with no screen saver to ask: there is nothing to give the engine.
    assert!(keep_awake::over(connect()).is_none());

    let saver = Saver::default();
    let _service = zbus::block_on(
        Builder::address(address.trim())
            .name("org.freedesktop.ScreenSaver")
            .serve_at("/org/freedesktop/ScreenSaver", saver.clone())
            .build(),
    )
    .expect("the stand-in serves");

    let keeper = keep_awake::over(connect()).expect("there is a screen saver");
    keeper.acquire(WakeLockType::Screen).unwrap();
    wait_for(&saver, "Inhibit Preck");
    keeper.release(WakeLockType::Screen).unwrap();
    wait_for(&saver, "Inhibit Preck, UnInhibit 7");

    // A lock that is still held when the engine goes is given back.
    keeper.acquire(WakeLockType::Screen).unwrap();
    drop(keeper);
    wait_for(
        &saver,
        "Inhibit Preck, UnInhibit 7, Inhibit Preck, UnInhibit 7",
    );
}
