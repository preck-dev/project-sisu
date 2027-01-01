// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A document written into a frame whose address is still loading (issue #1946).

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::rc::Rc;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use servo::WebViewBuilder;
use servo_config::opts;
use url::Url;

use crate::common::{ServoTest, WebViewDelegateImpl};
use crate::{page_limit, spin_for_at_most};

tests![
    test_document_open_stops_the_load_of_a_frame_in_one_process,
    test_document_open_stops_the_load_of_a_frame_in_several_processes,
];

/// The page writes into its frame at once, or (`#asked`) when the server has the request for the
/// frame's address. The server answers that request only after the write. With `#open` the
/// written document is not closed, with `#stopped` it is stopped instead.
const PAGE: &str = "<!DOCTYPE html><title>loading</title><body><script>
const frame = document.createElement('iframe');
let loads = 0;
let loadsAtPageLoad = 'none';
onload = () => loadsAtPageLoad = loads;
frame.onload = () => loads++;
frame.src = '/held';
document.body.appendChild(frame);
async function write() {
  if (location.hash == '#asked') await fetch('/asked');
  const doc = frame.contentDocument;
  doc.open();
  doc.write('<body>written<script>parent.ran = true;</' + 'script>');
  if (location.hash == '#stopped') frame.contentWindow.stop();
  else if (location.hash != '#open') doc.close();
  await fetch('/written');
  // Time for the answer to the frame's address to take the document's place, if it can.
  setTimeout(() => {
    document.title = `${frame.contentDocument.body.firstChild.textContent} ${window.ran} ${loads} ${loadsAtPageLoad}`;
  }, 2000);
}
write();
</script>";

/// What the server has heard of the page.
#[derive(Default)]
struct Heard {
    /// The request for the frame's address.
    asked: bool,
    /// That the document is written.
    written: bool,
}

fn answer(stream: &mut TcpStream, body: &str) {
    // The engine may have closed the connection of the load that it stopped.
    let _ = write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nConnection: close\r\n\
         Cache-Control: no-store\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
}

fn serve(listener: TcpListener) {
    let heard = Arc::new((Mutex::new(Heard::default()), Condvar::new()));
    for mut stream in listener.incoming().flatten() {
        let heard = heard.clone();
        std::thread::spawn(move || {
            let mut request = [0; 4096];
            let length = stream.read(&mut request).unwrap_or(0);
            let request = &request[..length];
            let (state, changed) = &*heard;
            let wait_for = |what: fn(&Heard) -> bool| {
                let state = state.lock().expect("The state");
                drop(
                    changed
                        .wait_timeout_while(state, Duration::from_secs(30), |heard| !what(heard))
                        .expect("The state"),
                );
            };
            let note = |what: fn(&mut Heard)| {
                what(&mut state.lock().expect("The state"));
                changed.notify_all();
            };
            if request.starts_with(b"GET /held ") {
                note(|heard| heard.asked = true);
                wait_for(|heard| heard.written);
                answer(&mut stream, "<!DOCTYPE html><body>held");
            } else if request.starts_with(b"GET /asked ") {
                wait_for(|heard| heard.asked);
                answer(&mut stream, "");
            } else if request.starts_with(b"GET /written ") {
                note(|heard| heard.written = true);
                answer(&mut stream, "");
            } else {
                answer(&mut stream, PAGE);
            }
        });
    }
}

fn test_document_open_stops_the_load_of_a_frame(multiprocess: bool) {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = multiprocess;
        builder.opts(opts)
    });

    // The written document stays and its script has run. Then the number of `load` events of
    // the `<iframe>`, and that number when the page's own `load` came.
    for (when, expected) in [
        ("", "written true 1 1"),
        ("#asked", "written true 1 1"),
        // Nothing waits for a document that is not closed, or that is stopped.
        ("#open", "written true 0 0"),
        ("#stopped", "written true 0 0"),
    ] {
        // A server for each page: what one has heard does not answer for the other.
        let listener = TcpListener::bind("127.0.0.1:0").expect("A listener");
        let port = listener
            .local_addr()
            .expect("The listener's address")
            .port();
        std::thread::spawn(move || serve(listener));

        let url = Url::parse(&format!("http://127.0.0.1:{port}/page{when}")).expect("A URL");
        let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
            .url(url)
            .delegate(Rc::new(WebViewDelegateImpl::default()))
            .build();
        let told = || {
            webview
                .page_title()
                .filter(|title| title.starts_with("written ") || title.starts_with("held "))
        };
        let limit = page_limit(Duration::from_secs(20));
        spin_for_at_most(&servo_test, limit, || told().is_none());
        assert_eq!(told().as_deref(), Some(expected), "{when:?}");
    }
}

fn test_document_open_stops_the_load_of_a_frame_in_one_process() {
    test_document_open_stops_the_load_of_a_frame(false);
}

fn test_document_open_stops_the_load_of_a_frame_in_several_processes() {
    test_document_open_stops_the_load_of_a_frame(true);
}
