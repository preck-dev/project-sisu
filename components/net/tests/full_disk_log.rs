// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A file of the profile that cannot be written is said once in the log, not at every try
//! (issue #2931). Its own program: a process has one logger.

use std::fs;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::Duration;

use embedder_traits::{EventLoopWaker, GenericEmbedderProxy};
use net::async_runtime::init_async_runtime;
use net::connector::CACertificates;
use net::protocols::ProtocolRegistry;
use net::resource_thread::new_core_resource_thread;
use net_traits::{CookieSource, ResourceThreads};
use profile_traits::mem::ProfilerChan as MemProfilerChan;
use profile_traits::time::ProfilerChan;
use servo_base::generic_channel;
use servo_url::ServoUrl;
use tempfile::TempDir;

/// Counts the records that say that the cookie file could not be written.
struct Log(AtomicUsize);

impl log::Log for Log {
    fn enabled(&self, _: &log::Metadata) -> bool {
        true
    }

    fn log(&self, record: &log::Record) {
        let line = record.args().to_string();
        if line.starts_with("couldn't write") && line.contains("cookie_jar.json") {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    fn flush(&self) {}
}

static LOG: Log = Log(AtomicUsize::new(0));

#[derive(Clone)]
struct NoWaker;

impl EventLoopWaker for NoWaker {
    fn wake(&self) {}
    fn clone_box(&self) -> Box<dyn EventLoopWaker> {
        Box::new(self.clone())
    }
}

#[test]
fn test_a_file_that_cannot_be_written_is_logged_once() {
    log::set_logger(&LOG).unwrap();
    log::set_max_level(log::LevelFilter::Warn);
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let _runtime = init_async_runtime();

    let (profiler, _profiler) = generic_channel::channel().unwrap();
    let (memory, _memory) = generic_channel::channel().unwrap();
    let (embedder, _) = crossbeam_channel::unbounded();
    let directory = TempDir::new().unwrap();
    let (thread, _private_thread) = new_core_resource_thread(
        None,
        ProfilerChan(Some(profiler)),
        MemProfilerChan(memory),
        GenericEmbedderProxy {
            sender: embedder,
            event_loop_waker: Box::new(NoWaker),
        },
        directory.path().to_owned(),
        directory.path().to_owned(),
        CACertificates::Default,
        false,
        Arc::new(ProtocolRegistry::default()),
    );
    fs::create_dir(directory.path().join("cookie_jar.json.new")).unwrap();

    let mut cookie = cookie::Cookie::new("kept", "1");
    cookie.set_max_age(cookie::time::Duration::days(1));
    ResourceThreads::new(thread).set_cookie_for_url(
        ServoUrl::parse("http://first.test/").unwrap(),
        cookie,
        CookieSource::HTTP,
    );
    // Two tries or more: one every 5 seconds.
    thread::sleep(Duration::from_secs(12));
    assert_eq!(LOG.0.load(Ordering::SeqCst), 1);
}
