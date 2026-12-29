// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! No connection to client storage while `navigator.storage` is switched off (check 69, issue
//! #2268). The preference is the whole program's, so this is its only test.

use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::Duration;

use preck_broker::{ProcessRecord, constellation};
use servo_base::generic_channel::GenericCallback;
use servo_base::id::{
    PainterId, PipelineNamespace, PipelineNamespaceId, TEST_PIPELINE_ID, WebViewId,
};
use servo_constellation_traits::ScriptToConstellationMessage as M;
// The list of public suffixes is read through the resource reader, as in the engine.
use servo_default_resources as _;
use servo_url::ServoUrl;
use storage_traits::client_storage::connection::ToClient;
use webrender_api::IdNamespace;

const PATIENCE: Duration = Duration::from_secs(30);

#[test]
fn check_69_no_connection_while_the_storage_manager_is_switched_off() {
    // `constellation::check`.
    PipelineNamespace::install(PipelineNamespaceId(9));
    let record = ProcessRecord::quiet("test");
    let webview = WebViewId::new(PainterId::from(IdNamespace(3)));
    let url = ServoUrl::parse("https://www.own.example/").expect("an address");
    record.hold_url(&url);
    record.hold_pipeline(TEST_PIPELINE_ID, webview, &url);
    let ask = || {
        let (held, dropped) = channel::<()>();
        let process = GenericCallback::new(move |_: Result<ToClient, _>| {
            let _held = &held;
        })
        .expect("a callback");
        let message = M::NewClientStorageConnection(url.origin(), process);
        let passed = constellation::rule(&record, (webview, TEST_PIPELINE_ID, message));
        (passed, dropped)
    };

    assert!(!servo_config::pref!(dom_storage_manager_api_enabled));
    let (passed, dropped) = ask();
    assert!(passed.is_none());
    assert_eq!(record.refused(), 1);
    assert_eq!(
        dropped.recv_timeout(PATIENCE),
        Err(RecvTimeoutError::Disconnected),
        "the process's end is closed"
    );
    assert_eq!(record.storage_connections(), 0);

    let mut preferences = servo_config::prefs::get().clone();
    preferences.dom_storage_manager_api_enabled = true;
    servo_config::prefs::set(preferences);
    let (passed, _dropped) = ask();
    assert!(passed.is_some(), "{:?}", record.refusals());
    assert_eq!(record.refused(), 1);
    assert_eq!(record.storage_connections(), 1);
}
