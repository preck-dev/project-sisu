// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A form whose file fields hold no file sends an empty file for each (issue #2229).

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::thread;

use preck_broker::trail;
use servo::{JSValue, WebViewBuilder};
use servo_config::opts;
use url::Url;

use crate::common::{ServoTest, WebViewDelegateImpl, evaluate_javascript};
use crate::wait_for_title;

tests![
    test_an_unused_file_field_sends_an_empty_file_in_one_process,
    test_an_unused_file_field_sends_an_empty_file_in_several_processes,
];

/// The `Content-Type` and the body of each form that was sent.
type Forms = Arc<Mutex<Vec<(String, Vec<u8>)>>>;

/// `untouched` never had a list of files; the script gives `emptied` a list without a file.
const PAGE: &str = "<!DOCTYPE html><title>form</title>\
    <form action=/sent method=post enctype=multipart/form-data>\
    <input name=before value=a>\
    <input type=file name=untouched>\
    <input type=file name=emptied>\
    <input name=after value=b></form>";

/// Answers one request, and writes down what is posted.
fn answer(stream: TcpStream, forms: &Forms) {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    if reader.read_line(&mut line).unwrap_or(0) == 0 {
        return;
    }
    let mut length = 0;
    let mut content_type = String::new();
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header).unwrap_or(0) == 0 || header == "\r\n" {
            break;
        }
        if let Some((name, value)) = header.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                length = value.trim().parse().unwrap_or(0);
            } else if name.eq_ignore_ascii_case("content-type") {
                content_type = value.trim().to_owned();
            }
        }
    }
    let mut body = vec![0; length];
    if reader.read_exact(&mut body).is_err() {
        return;
    }
    let page = if line.starts_with("POST /sent ") {
        forms.lock().unwrap().push((content_type, body));
        "<!DOCTYPE html><title>sent</title>"
    } else {
        PAGE
    };
    let _ = write!(
        reader.get_mut(),
        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\
         Connection: close\r\n\r\n{page}",
        page.len()
    );
}

fn server() -> (Url, Forms) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let port = listener.local_addr().expect("an address").port();
    let forms = Forms::default();
    let written = forms.clone();
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let written = written.clone();
            thread::spawn(move || answer(stream, &written));
        }
    });
    let url = Url::parse(&format!("http://127.0.0.1:{port}/")).expect("an address");
    (url, forms)
}

/// What a script sees of the two fields.
const LOOK: &str = r#"
    const form = document.forms[0];
    form.elements.emptied.files = new DataTransfer().files;
    const data = new FormData(form);
    ["untouched", "emptied"].map(name => data.getAll(name).map(value =>
        value instanceof File
            ? `file "${value.name}" ${value.type} ${value.size}`
            : `text "${value}"`).join()).join("; ")
"#;

fn an_unused_file_field_sends_an_empty_file(multiprocess: bool) {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = multiprocess;
        builder.opts(opts)
    });
    let (url, forms) = server();
    trail::keep();

    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .url(url)
        .build();
    assert!(wait_for_title(&servo_test, &webview, "form"));
    let seen = evaluate_javascript(&servo_test, webview.clone(), LOOK);
    let empty = "file \"\" application/octet-stream 0";
    assert_eq!(seen, Ok(JSValue::String(format!("{empty}; {empty}"))));

    let submitted = evaluate_javascript(
        &servo_test,
        webview.clone(),
        "document.forms[0].submit(); true",
    );
    assert_eq!(submitted, Ok(JSValue::Boolean(true)));
    assert!(wait_for_title(&servo_test, &webview, "sent"));

    let forms = forms.lock().unwrap().clone();
    assert_eq!(forms.len(), 1);
    let (content_type, body) = &forms[0];
    let boundary = content_type
        .strip_prefix("multipart/form-data; boundary=")
        .expect("a boundary");
    let expected = format!(
        "--{boundary}\r\n\
         Content-Disposition: form-data; name=\"before\"\r\n\r\na\r\n\
         --{boundary}\r\n\
         Content-Disposition: form-data; name=\"untouched\"; filename=\"\"\r\n\
         Content-Type: application/octet-stream\r\n\r\n\r\n\
         --{boundary}\r\n\
         Content-Disposition: form-data; name=\"emptied\"; filename=\"\"\r\n\
         Content-Type: application/octet-stream\r\n\r\n\r\n\
         --{boundary}\r\n\
         Content-Disposition: form-data; name=\"after\"\r\n\r\nb\r\n\
         --{boundary}--\r\n"
    );
    assert_eq!(String::from_utf8_lossy(body), expected);
    assert_eq!(trail::refusals(), Vec::<String>::new());
}

fn test_an_unused_file_field_sends_an_empty_file_in_one_process() {
    an_unused_file_field_sends_an_empty_file(false);
}

fn test_an_unused_file_field_sends_an_empty_file_in_several_processes() {
    an_unused_file_field_sends_an_empty_file(true);
}
