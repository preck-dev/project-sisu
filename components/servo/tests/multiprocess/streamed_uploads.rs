// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A body that a page streams to a slow server (issue #2845), with several processes.

use crate::common::slow_upload::upload_to_a_slow_server;

tests![
    test_a_streamed_body_waits_for_a_slow_server_over_http1,
    test_a_streamed_body_waits_for_a_slow_server_over_http2,
];

fn test_a_streamed_body_waits_for_a_slow_server_over_http1() {
    upload_to_a_slow_server(true, false);
}

fn test_a_streamed_body_waits_for_a_slow_server_over_http2() {
    upload_to_a_slow_server(true, true);
}
