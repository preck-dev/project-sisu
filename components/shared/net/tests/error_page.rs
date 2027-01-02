// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What an error page shows of the reason a load failed (#2786).

use net_traits::fill_reason;

#[test]
fn test_the_reason_goes_into_an_error_page_as_text() {
    assert_eq!(
        fill_reason("<p>${reason}</p>", "<script>a &amp; b</script>"),
        "<p>&lt;script&gt;a &amp;amp; b&lt;/script&gt;</p>"
    );
}
