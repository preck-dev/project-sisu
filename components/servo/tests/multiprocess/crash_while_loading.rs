// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A content process that ends while another page is still loading (issue #1383): that of the
//! page shown, and that of the new page.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

use url::Url;

use crate::content_processes;
use crate::multiprocess::lost_pages::Tab;

tests![
    test_back_goes_one_entry_after_a_crash_while_back_loads,
    test_a_crash_of_the_tab_takes_back_a_load_of_a_frame_from_history,
    test_a_lost_new_page_leaves_the_page_shown_and_reload_loads_the_new_address,
    test_a_lost_load_from_history_keeps_the_page_shown_until_its_crash_page,
];

/// The address of a server whose page `/once` is not answered when it is asked for the
/// `held`th time, and how often it was asked for.
fn holds_one_answer(held: usize) -> (Url, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let url = format!(
        "http://{}/once",
        listener.local_addr().expect("the address")
    );
    let asked: Arc<AtomicUsize> = Arc::default();
    let count = asked.clone();
    thread::spawn(move || {
        let mut unanswered = Vec::new();
        for mut stream in listener.incoming().flatten() {
            let mut request = [0; 4096];
            let length = stream.read(&mut request).unwrap_or(0);
            if !request[..length].starts_with(b"GET /once ") {
                continue;
            }
            if count.fetch_add(1, Ordering::SeqCst) + 1 == held {
                unanswered.push(stream);
                continue;
            }
            let body = "<!DOCTYPE html><title>/once</title><body>/once";
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nCache-Control: no-store\r\n\
                 Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    (Url::parse(&url).expect("a URL"), asked)
}

/// A tab with the entries `/first`, `/once` and `/third`, which it shows. The process of
/// `/once` is gone, so that the history has to load it again. Returns the process of `/third`:
/// the embedder's load of another site starts one, so it is not that of `/first`.
fn tab_with_a_lost_page_in_the_middle(once: &Url) -> (Tab, Vec<u32>) {
    let tab = Tab::open();
    let of_once = tab.processes_started_by(|| {
        tab.webview.load(once.clone());
    });
    tab.shows("/once");
    let of_third = tab.processes_started_by(|| {
        tab.webview.load(tab.url("localhost", "/third"));
    });
    tab.shows("/third");
    tab.lose(&of_once);
    tab.settle();
    (tab, of_third)
}

fn test_back_goes_one_entry_after_a_crash_while_back_loads() {
    let (once, asked) = holds_one_answer(2);
    let (tab, of_third) = tab_with_a_lost_page_in_the_middle(&once);
    tab.webview.go_back(1);
    tab.until("the second request", || asked.load(Ordering::SeqCst) == 2);

    tab.lose(&of_third);
    tab.until("the crash", || tab.delegate.crashes.get() == 1);
    tab.shows_the_crash_page();
    // The crash page is that of the page that was shown, on the last entry.
    assert_eq!(
        tab.webview.url(),
        Some(tab.url("localhost", "/third")),
        "the address of the crash page"
    );
    assert!(!tab.webview.can_go_forward());

    tab.webview.go_back(1);
    tab.shows("/once");
    tab.webview.go_back(1);
    tab.shows("/first");
    tab.webview.go_forward(1);
    tab.shows("/once");
}

fn test_a_crash_of_the_tab_takes_back_a_load_of_a_frame_from_history() {
    let (once, asked) = holds_one_answer(2);
    let tab = Tab::open();
    let of_tab = content_processes(&tab.list);
    tab.webview.load(tab.url("localhost", "/third"));
    tab.shows("/third");
    tab.add_frame(once.as_str());
    tab.comes_true("said.join() === 'frame'");
    // The frame goes on to a page of the tab's process. Its first one is only in the history:
    // it is closed, and its process, which holds no other page, ends by itself.
    tab.run("document.querySelector('iframe').src = '/other'; null");
    tab.comes_true("said.join() === 'frame,frame'");
    tab.settle();
    let first_back = tab.webview.go_back(1);
    tab.until("the second request", || asked.load(Ordering::SeqCst) == 2);
    // The page's own Back waits until the frame has its page. (The person's would end the
    // wait, and leave the page.)
    tab.run("history.back(); null");
    tab.settle();

    tab.lose(&of_tab);
    tab.until("the crash", || tab.delegate.crashes.get() == 1);
    tab.shows_the_crash_page();
    assert!(!tab.webview.can_go_forward());
    // It does not wait for the frame that is gone.
    tab.until("the end of the Back", || {
        tab.delegate.traversed.borrow().contains(&first_back)
    });
}

fn test_a_lost_new_page_leaves_the_page_shown_and_reload_loads_the_new_address() {
    let (once, asked) = holds_one_answer(1);
    let tab = Tab::open();
    let of_new_page = tab.processes_started_by(|| {
        tab.webview.load(once.clone());
    });
    tab.until("the request", || asked.load(Ordering::SeqCst) == 1);

    tab.lose(&of_new_page);
    tab.until("the crash", || tab.delegate.crashes.get() == 1);
    // Told when the crash page had taken the place of the page shown.
    assert_eq!(*tab.delegate.url_at_crash.borrow(), Some(once.clone()));
    tab.shows_the_crash_page();
    // The page shown before was not closed: it is there without being asked for again.
    tab.webview.go_back(1);
    tab.shows("/first");
    assert_eq!(tab.times_asked("/first"), 1);
    tab.webview.go_forward(1);
    tab.shows_the_crash_page();

    tab.webview.reload();
    tab.shows("/once");
    assert_eq!(asked.load(Ordering::SeqCst), 2);
    assert_eq!(tab.delegate.crashes.get(), 1);
}

fn test_a_lost_load_from_history_keeps_the_page_shown_until_its_crash_page() {
    let (once, asked) = holds_one_answer(2);
    let (tab, _) = tab_with_a_lost_page_in_the_middle(&once);
    let of_new_page = tab.processes_started_by(|| {
        tab.webview.go_back(1);
    });
    tab.until("the second request", || asked.load(Ordering::SeqCst) == 2);

    tab.lose(&of_new_page);
    tab.until("the crash", || tab.delegate.crashes.get() == 1);
    assert_eq!(*tab.delegate.url_at_crash.borrow(), Some(once.clone()));
    tab.shows_the_crash_page();

    tab.webview.go_forward(1);
    tab.shows("/third");
    assert_eq!(tab.times_asked("/third"), 1);
    tab.webview.go_back(1);
    tab.shows_the_crash_page();
    tab.webview.reload();
    tab.shows("/once");
}
