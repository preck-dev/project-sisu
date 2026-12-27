// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A frame whose `src` is answered with 204, 205 or a file to download does not keep the page
//! around it from loading (issue #1434). The frame is of the page's own site or of another one.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use servo::{JSValue, LoadStatus, WebViewBuilder};
use servo_config::opts;
use servo_config::prefs::Preferences;
use url::Url;

use crate::common::{ServoTest, WebViewDelegateImpl, evaluate_javascript};
use crate::{first_page_seen, page_limit, spin_for_at_most, wait_for_title};

// One test for each moment, so that each ends within the time that a test has.
tests![
    test_frame_first_src_without_page_in_one_process,
    test_frame_first_src_without_page_in_several_processes,
    test_frame_src_changed_while_loading_without_page_in_one_process,
    test_frame_src_changed_while_loading_without_page_in_several_processes,
    test_frame_src_changed_after_a_page_without_page_in_one_process,
    test_frame_src_changed_after_a_page_without_page_in_several_processes,
];

#[derive(Default)]
struct Requests {
    seen: Vec<String>,
    /// The requests for `/gate/...` that are not answered yet.
    gated: Vec<(String, TcpStream)>,
}

/// A server on the loopback address. `/none/...` is answered without a page, `/held` never, and
/// `/gate/...` when the test says so.
struct Server {
    port: u16,
    requests: Arc<Mutex<Requests>>,
}

impl Server {
    fn new() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("A listener");
        let port = listener
            .local_addr()
            .expect("The listener's address")
            .port();
        let requests = Arc::new(Mutex::new(Requests::default()));
        let shared = requests.clone();
        std::thread::spawn(move || {
            let held = Arc::new(Mutex::new(Vec::new()));
            for mut stream in listener.incoming().flatten() {
                let shared = shared.clone();
                let held = held.clone();
                std::thread::spawn(move || {
                    let mut request = [0; 4096];
                    let length = stream.read(&mut request).unwrap_or(0);
                    let request = String::from_utf8_lossy(&request[..length]);
                    let Some(path) = request.split(' ').nth(1) else {
                        return;
                    };
                    {
                        let mut shared = shared.lock().unwrap();
                        shared.seen.push(path.to_owned());
                        if path.starts_with("/gate/") {
                            shared.gated.push((path.to_owned(), stream));
                            return;
                        }
                    }
                    if path == "/held" {
                        held.lock().unwrap().push(stream);
                        return;
                    }
                    let _ = stream.write_all(answer(path, port).as_bytes());
                });
            }
        });
        Self { port, requests }
    }

    fn url(&self, path: &str) -> Url {
        Url::parse(&format!("http://localhost:{}{path}", self.port)).expect("A URL")
    }

    fn was_asked_for(&self, path: &str) -> bool {
        let requests = self.requests.lock().unwrap();
        requests.seen.iter().any(|seen| seen == path)
    }

    fn open_gate(&self, path: &str) {
        let mut requests = self.requests.lock().unwrap();
        for (gated, stream) in &mut requests.gated {
            if gated == path {
                let _ = stream.write_all(
                    b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                );
            }
        }
    }
}

/// The answer to a request for `path`, which is `/none/...`, a frame's first page, or
/// `/around/<when>/<site>/<kind>`: the page around the frame.
fn answer(path: &str, port: u16) -> String {
    if path.starts_with("/none/") {
        return if path.ends_with("/204") {
            "HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n".to_owned()
        } else if path.ends_with("/205") {
            "HTTP/1.1 205 Reset Content\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                .to_owned()
        } else {
            "HTTP/1.1 200 OK\r\nContent-Disposition: attachment\r\nContent-Length: 4\r\n\
             Connection: close\r\n\r\nfile"
                .to_owned()
        };
    }

    let body = match path.split('/').collect::<Vec<_>>()[..] {
        ["", "around", when, site, kind] => {
            // `127.0.0.1` is another site than `localhost`, where the page around is.
            let origin = match site {
                "other" => format!("http://127.0.0.1:{port}"),
                _ => String::new(),
            };
            let none = format!("{origin}/none/{when}/{site}/{kind}");
            let frame = match when {
                // The `src` that the frame is made with.
                "first" => format!("<iframe src='{none}'></iframe>"),
                // Changed while the frame still loads its first `src`.
                "loading" => format!(
                    "<iframe src='/held'></iframe>\
                     <script>document.querySelector('iframe').src = '{none}'</script>"
                ),
                // Changed after the frame showed a page. The gate keeps the page around loading
                // until then. The change is a task of its own: one made by the `load` listener
                // itself would not be waited for.
                _ => format!(
                    "<img src='/gate/{site}/{kind}'><iframe src='{origin}/shown' \
                     onload=\"if (!window.changed) {{ window.changed = true; \
                     setTimeout(() => this.src = '{none}') }}\"></iframe>"
                ),
            };
            format!(
                "<!DOCTYPE html><title>loading</title>\
                 <body onload=\"document.title = 'loaded'\">{frame}"
            )
        },
        _ => "<!DOCTYPE html><p>shown</p>".to_owned(),
    };
    format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\
         Connection: close\r\n\r\n{body}",
        body.len()
    )
}

fn test_frame_src_without_page(when: &str, multiprocess: bool) {
    let servo_test = ServoTest::new_with_builder(move |builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = multiprocess;
        let mut preferences = Preferences::default();
        preferences.network_proxy_mode = "none".into();
        builder.opts(opts).preferences(preferences)
    });
    let server = Server::new();

    for site in ["same", "other"] {
        for kind in ["204", "205", "download"] {
            let path = format!("/around/{when}/{site}/{kind}");
            let none = format!("/none/{when}/{site}/{kind}");
            let tab = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
                .url(server.url(&path))
                .delegate(std::rc::Rc::new(WebViewDelegateImpl::default()))
                .build();

            if when == "shown" {
                let gate = format!("/gate/{site}/{kind}");
                let failed =
                    spin_for_at_most(&servo_test, page_limit(Duration::from_secs(10)), || {
                        !server.was_asked_for(&none) || !server.was_asked_for(&gate)
                    });
                assert!(!failed, "{path}: the frame's `src` was not changed");
                server.open_gate(&gate);
            }

            let failed = spin_for_at_most(&servo_test, page_limit(Duration::from_secs(10)), || {
                tab.load_status() != LoadStatus::Complete
            });
            assert!(!failed, "{path}: {:?}", tab.load_status());
            first_page_seen();
            assert!(
                wait_for_title(&servo_test, &tab, "loaded"),
                "{path}: the page got no `load` event"
            );
            assert!(server.was_asked_for(&none), "{path}");

            // A frame does not download yet (`net/download.rs`): it shows the file. What
            // another site's frame shows cannot be read from here.
            if site == "same" && kind != "download" {
                let script = "const page = document.querySelector('iframe').contentDocument; \
                                  `${page.URL} ${page.body.textContent}`";
                let kept = if when == "shown" {
                    format!("{} shown", server.url("/shown"))
                } else {
                    "about:blank ".to_owned()
                };
                assert_eq!(
                    evaluate_javascript(&servo_test, tab.clone(), script),
                    Ok(JSValue::String(kept)),
                    "{path}"
                );
            }
        }
    }
}

fn test_frame_first_src_without_page_in_one_process() {
    test_frame_src_without_page("first", false);
}

fn test_frame_first_src_without_page_in_several_processes() {
    test_frame_src_without_page("first", true);
}

fn test_frame_src_changed_while_loading_without_page_in_one_process() {
    test_frame_src_without_page("loading", false);
}

fn test_frame_src_changed_while_loading_without_page_in_several_processes() {
    test_frame_src_without_page("loading", true);
}

fn test_frame_src_changed_after_a_page_without_page_in_one_process() {
    test_frame_src_without_page("shown", false);
}

fn test_frame_src_changed_after_a_page_without_page_in_several_processes() {
    test_frame_src_without_page("shown", true);
}
