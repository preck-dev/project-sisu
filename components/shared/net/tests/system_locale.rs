// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The language is the one that the options hold, not one that this process asks the system for
//! (issue #1976). Its own program: the options and the locale are set once.

use net_traits::get_current_locale;
use servo_config::opts::{Opts, initialize_options};

#[test]
fn the_locale_is_the_one_of_the_options() {
    initialize_options(Opts {
        // No system says this, so that the answer can only come from the options.
        system_locale: Some("tlh-AQ".to_owned()),
        ..Default::default()
    });
    assert_eq!(get_current_locale().0, "tlh-AQ");
    assert_eq!(get_current_locale().1, "tlh-AQ");
}
