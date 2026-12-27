// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the test content process and the test that starts it have in common: the payload, and the
//! sites and origins that the content process asks about.

// The program and the test each use only part of this file.
#![allow(dead_code)]

use embedder_traits::ScriptToEmbedderChan;
use ipc_channel::ipc::{IpcReceiver, IpcSender};
use net_traits::ResourceThreads;
use paint_api::CrossProcessPaintApi;
use serde::{Deserialize, Serialize};
use servo_base::id::{PipelineId, WebViewId};
use servo_constellation_traits::ScriptToConstellationSender;
use servo_url::ServoUrl;
use storage_traits::StorageThreads;

/// The site that the first process holds for the content process of the tests.
pub const OWN: &str = "http://www.own.example/page.html";
/// A site that it does not hold.
pub const OTHER: &str = "http://www.other.example/page.html";
/// A page of its own site that answers with a redirect to [`THIRD`].
pub const OWN_REDIRECTING: &str = "http://www.own.example/redirect.html";
/// A page of its own site that the first process did not put in the process (it is not named).
pub const OWN_NEXT: &str = "http://www.own.example/next.html";
/// Another site's page that the user's cookies open: JSON, answered to a `no-cors` request.
pub const ACCOUNT: &str = "http://www.other.example/account.json";
/// Another site's image, answered to a `no-cors` request.
pub const LOGO: &str = "http://www.other.example/logo.png";
/// The address that the redirect leads to, of the process's own site: a redirect to another site
/// is not the process's to follow (#941).
pub const THIRD: &str = "http://login.own.example/page.html";

pub fn own() -> ServoUrl {
    ServoUrl::parse(OWN).expect("an address")
}

pub fn other() -> ServoUrl {
    ServoUrl::parse(OTHER).expect("an address")
}

pub fn third() -> ServoUrl {
    ServoUrl::parse(THIRD).expect("an address")
}

/// What the content process is given: what the engine gives a content process, and two channels
/// of the test's own with which it reports and is told to go on.
#[derive(Serialize, Deserialize)]
pub struct Asks {
    pub resource_threads: ResourceThreads,
    pub storage_threads: StorageThreads,
    pub script_to_embedder_sender: ScriptToEmbedderChan,
    /// Its own way to the constellation and to painting (issue #396).
    pub script_to_constellation_sender: ScriptToConstellationSender,
    pub cross_process_paint_api: CrossProcessPaintApi,
    /// The page that the constellation put into it, and its web view; and a page and a web view
    /// that are another process's.
    pub webview_id: WebViewId,
    pub page: PipelineId,
    pub foreign_webview_id: WebViewId,
    pub foreign_page: PipelineId,
    /// The lines that say what the content process was answered, once for each of two parts.
    pub report: IpcSender<Vec<String>>,
    /// The test tells the content process to go on to the second part, after it has given the
    /// process a user action.
    pub go: IpcReceiver<()>,
}
