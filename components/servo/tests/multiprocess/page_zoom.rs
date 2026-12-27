// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Page zoom in several processes (issue #1314).

use servo_config::opts;

use crate::FIRST_PAGE_LIMIT;
use crate::common::{ServoTest, assert_the_picture_follows_the_page_zoom};

tests![test_the_picture_follows_the_page_zoom_in_several_processes];

fn test_the_picture_follows_the_page_zoom_in_several_processes() {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = true;
        builder.opts(opts)
    });
    servo_test.set_deadline(FIRST_PAGE_LIMIT + std::time::Duration::from_secs(4));
    assert_the_picture_follows_the_page_zoom(&servo_test);
}
