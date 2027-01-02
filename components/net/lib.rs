/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

#![deny(unsafe_code)]

pub mod async_runtime;
mod byte_range;
pub mod clearings;
pub mod connections;
pub mod connector;
pub mod cookie;
pub mod cookie_storage;
pub mod datagrams;
mod decoder;
mod devtools;
mod disk_cache;
#[cfg(windows)]
pub mod distrust_list;
pub mod door;
pub mod download;
pub mod embedder;
pub mod filemanager_thread;
mod hosts;
pub mod hsts;
pub mod http_cache;
pub mod http_loader;
pub mod image_cache;
pub mod local_directory_listing;
mod profile_saver;
pub mod protocols;
mod proxy_login;
pub mod request_interceptor;
pub mod resource_thread;
pub mod subresource_integrity;
mod svg_circles;
mod svg_drawing;
mod svg_work;
#[cfg(feature = "test-util")]
pub mod test_util;
mod websocket_loader;
mod zstd_reader;

/// An implementation of the [Fetch specification](https://fetch.spec.whatwg.org/)
pub mod fetch {
    pub mod cors_cache;
    pub mod fetch_params;
    pub mod headers;
    pub mod methods;
    pub mod preload_store;
}

/// A module for re-exports of items used in unit tests.
pub mod test {
    pub use crate::decoder::{BodyStreamError, DECODER_BUFFER_SIZE, Decoder, map_decode_error};
    pub use crate::hosts::parse_hostsfile;
    pub use crate::http_loader::HttpState;
}
