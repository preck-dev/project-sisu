// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The content security policy that came with a worker's script holds in the worker (issue #2115),
//! for service workers, shared workers and dedicated workers alike.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

use http::header::{CONTENT_SECURITY_POLICY, CONTENT_TYPE, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use servo::WebViewBuilder;
use servo_config::{opts, prefs};

use crate::common::ServoTest;

tests![test_a_worker_follows_the_policy_of_its_script];

/// The page has no policy of its own. It starts one worker of each kind with each policy.
const PAGE: &str = r#"<!doctype html><script>
    for (const policy of ["none", "strict", "wasm"]) {
        const script = "/worker.js?" + policy;
        navigator.serviceWorker.register(script, { scope: "/scope/" + policy + "/" });
        new SharedWorker(script);
        new Worker(script);
    }
    </script>"#;

/// Says what `eval`, `Function` and the compiling of an empty WebAssembly module came to.
const WORKER: &str = r#"
    const tried = what => { try { what(); return "ran"; } catch (error) { return error.name; } };
    const empty = new Uint8Array([0, 97, 115, 109, 1, 0, 0, 0]);
    fetch("/said/" + [
        self.constructor.name,
        location.search.slice(1),
        tried(() => eval("1")),
        tried(() => new Function("")),
        tried(() => new WebAssembly.Module(empty)),
    ].join(","));
    "#;

fn test_a_worker_follows_the_policy_of_its_script() {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = true;
        let mut preferences = prefs::Preferences::default();
        preferences.network_proxy_mode = "none".into();
        // Without it there is no storage key, and `register` rejects.
        preferences.dom_indexeddb_enabled = true;
        preferences.dom_serviceworker_enabled = true;
        builder.opts(opts).preferences(preferences)
    });
    let said = Arc::new(Mutex::new(BTreeSet::new()));
    let heard = said.clone();
    // After Servo: a server that is made first starts the async runtime, which Servo then cannot.
    let (server, url) = make_server(
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let path = request.uri().path();
            let (kind, body) = if let Some(what) = path.strip_prefix("/said/") {
                heard.lock().unwrap().insert(what.to_owned());
                ("text/plain", "")
            } else if path == "/worker.js" {
                let policy = match request.uri().query() {
                    Some("strict") => Some("script-src 'self'"),
                    Some("wasm") => Some("script-src 'self' 'wasm-unsafe-eval'"),
                    _ => None,
                };
                if let Some(policy) = policy {
                    response
                        .headers_mut()
                        .insert(CONTENT_SECURITY_POLICY, HeaderValue::from_static(policy));
                }
                ("text/javascript", WORKER)
            } else {
                ("text/html", PAGE)
            };
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static(kind));
            *response.body_mut() = make_body(body.as_bytes().to_vec());
        },
    );

    let _webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(url.url().into_url())
        .build();

    // What the compiling of a module comes to where the policy allows it. Boa has it compiled by
    // `preck-wasm-compiler`, a program beside the browser's, and there is none beside a test program:
    // a `RangeError` then, which is still not the `CompileError` of the policy.
    let compiled = if cfg!(feature = "spidermonkey") {
        "ran"
    } else {
        "RangeError"
    };
    let mut expected = BTreeSet::new();
    for kind in [
        "ServiceWorkerGlobalScope",
        "SharedWorkerGlobalScope",
        "DedicatedWorkerGlobalScope",
    ] {
        expected.insert(format!("{kind},none,ran,ran,{compiled}"));
        expected.insert(format!("{kind},strict,EvalError,EvalError,CompileError"));
        expected.insert(format!("{kind},wasm,EvalError,EvalError,{compiled}"));
    }
    servo_test.spin_for(
        || format!("nine workers, heard {:?}", said.lock().unwrap()),
        || said.lock().unwrap().len() < expected.len(),
    );
    assert_eq!(*said.lock().unwrap(), expected);

    let _ = server.close();
}
