// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Issue #917: a panic in a callback of a route that one content process writes ends that
//! process, and no other.
//!
//! The test runs itself again as a program of its own: the test runs set
//! `PRECK_IPC_ROUTER_PANIC=abort`, with which the router would end the program at the panic.

use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

use crossbeam_channel::unbounded;
use embedder_traits::EventLoopWaker;
use paint_api::PaintMessage;
use preck_broker::{ProcessRecord, admit_callback, admit_paint};
use servo_base::Epoch;
use servo_base::generic_channel::SendError;
use servo_base::id::{
    Index, PainterId, PipelineId, PipelineNamespace, PipelineNamespaceId, WebViewId,
};
use servo_config::opts::{self, Opts};
use servo_url::ServoUrl;
use webrender_api::IdNamespace;

const WAIT: Duration = Duration::from_secs(20);
const CHILD: &str = "PRECK_ROUTER_PANIC_TEST_CHILD";

/// A waker that panics, to make a callback of painting's channel panic.
struct PanicWaker;

impl EventLoopWaker for PanicWaker {
    fn clone_box(&self) -> Box<dyn EventLoopWaker> {
        Box::new(PanicWaker)
    }

    fn wake(&self) {
        panic!("a panic that the test asks for");
    }
}

fn is_ended(record: &ProcessRecord) -> bool {
    record.why_to_end(Duration::from_secs(60)).is_some()
}

fn wait_until_ended(record: &ProcessRecord, what: &str) {
    let deadline = Instant::now() + WAIT;
    while !is_ended(record) {
        assert!(
            Instant::now() < deadline,
            "{what}: the process is not ended"
        );
        thread::sleep(Duration::from_millis(5));
    }
}

fn panics_end_the_writer_alone() {
    opts::initialize_options(Opts {
        multiprocess: true,
        ..Opts::default()
    });
    PipelineNamespace::install(PipelineNamespaceId(900));

    let honest = ProcessRecord::quiet("honest".to_owned());
    let (heard, received) = unbounded();
    let working = admit_callback(&honest, move |message: Result<u32, _>| {
        let _ = heard.send(message.expect("a number"));
    })
    .expect("a callback");

    // A callback made as the real ones are.
    let first = ProcessRecord::quiet("first".to_owned());
    let failing = admit_callback(&first, |message: Result<u32, _>| {
        assert_ne!(
            message.expect("a number"),
            1,
            "a panic that the test asks for"
        );
    })
    .expect("a callback");
    failing.send(0).expect("sent");
    failing.send(1).expect("sent");
    wait_until_ended(&first, "a callback");

    // Painting's channel.
    let second = ProcessRecord::quiet("second".to_owned());
    let webview = WebViewId::new(PainterId::from(IdNamespace(1)));
    let page = PipelineId {
        namespace_id: PipelineNamespaceId(1),
        index: Index::new(1).expect("an index"),
    };
    let url = ServoUrl::parse("http://www.own.example/").expect("an address");
    second.hold_pipeline(page, webview, &url);
    let (painting, _port) = unbounded::<Result<PaintMessage, SendError>>();
    let api = admit_paint(&second, painting, Box::new(PanicWaker));
    assert!(!is_ended(&second));
    api.update_epoch(webview, page, Epoch(1));
    wait_until_ended(&second, "painting's channel");

    working.send(3).expect("sent");
    assert_eq!(
        received.recv_timeout(WAIT),
        Ok(3),
        "the other route is not read"
    );
    assert_eq!(honest.refused(), 0);
    assert!(!is_ended(&honest));
}

#[test]
fn a_panic_in_a_callback_ends_the_process_that_writes_the_route() {
    if std::env::var_os(CHILD).is_some() {
        panics_end_the_writer_alone();
        return;
    }
    let status = Command::new(std::env::current_exe().expect("this program"))
        .args([
            "--exact",
            "a_panic_in_a_callback_ends_the_process_that_writes_the_route",
        ])
        .arg("--nocapture")
        .env(CHILD, "1")
        .env_remove("PRECK_IPC_ROUTER_PANIC")
        .status()
        .expect("running the test");
    assert!(status.success(), "{status}");
}
