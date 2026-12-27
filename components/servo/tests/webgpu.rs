// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! WebGPU integration tests.
mod common;

use std::rc::Rc;

use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use servo::{JSValue, WebViewBuilder};
use servo_config::prefs::Preferences;

use crate::common::{ServoTest, WebViewDelegateImpl, evaluate_javascript};

/// Asks for an adapter and a device, and leaves in `window.answer` what they say of the card.
const ASK_FOR_THE_ADAPTER: &str = r#"
  (async () => {
    const adapter = await navigator.gpu.requestAdapter();
    if (!adapter) return "no adapter";
    const device = await adapter.requestDevice();
    const software = navigator.platform.startsWith("Linux") || navigator.platform.startsWith("Win");
    const told = info => [info.vendor, info.architecture, info.device, info.description];
    const expected = ["software", "", "", "Software Renderer"];
    const wrong = [];
    for (const [what, info] of [["adapter", adapter.info], ["device", device.adapterInfo]]) {
      const got = JSON.stringify(told(info));
      if (software && got !== JSON.stringify(expected)) wrong.push(`${what}: ${got}`);
      if (info.architecture !== "" || info.device !== "") wrong.push(`${what}: ${got}`);
    }
    return wrong.join("\n");
  })().then(answer => window.answer = answer, error => window.answer = String(error));
"#;

/// A page is told only the maker and family of the adapter (issue #1741). The tests have no
/// graphics card, and software has one name.
#[test]
fn test_a_page_is_not_told_the_adapters_own_name() {
    assert!(
        cfg!(feature = "webgpu"),
        "Build this test with the `webgpu` feature, or there is no navigator.gpu",
    );

    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut preferences = Preferences::default();
        preferences.network_proxy_mode = "none".into();
        preferences.dom_webgpu_enabled = true;
        builder.preferences(preferences)
    });
    // WebGPU is only for a secure context, which a page from this computer is.
    let (server, url) = make_server(
        |_: HyperRequest<Incoming>, response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            *response.body_mut() = make_body(b"<!DOCTYPE html>".to_vec());
        },
    );
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(url.url().into_url())
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .build();

    let _ = evaluate_javascript(&servo_test, webview.clone(), ASK_FOR_THE_ADAPTER);
    let answer = || evaluate_javascript(&servo_test, webview.clone(), "window.answer");
    servo_test.spin_for(
        || "the adapter and the device".to_owned(),
        || !matches!(answer(), Ok(JSValue::String(_))),
    );
    assert_eq!(answer(), Ok(JSValue::String(String::new())));

    let _ = server.close();
}
