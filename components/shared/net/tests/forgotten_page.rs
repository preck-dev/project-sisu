// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A page that the first process does not know, while the person allows embedded sites
//! everywhere. It has a process of its own: what it sets holds for the whole of it.

use net_traits::third_party;
use servo_base::id::{Index, PipelineId, PipelineNamespaceId};
use servo_config::prefs;
// The list of public suffixes is read through the resource reader, as in the engine.
use servo_default_resources as _;
use servo_url::ServoUrl;

#[test]
fn a_forgotten_page_has_no_storage_and_shares_no_blob() {
    let mut preferences = prefs::get().clone();
    preferences.network_cookies_third_party_blocked = false;
    prefs::set(preferences);
    third_party::every_page_is_noted();

    let forgotten = PipelineId {
        namespace_id: PipelineNamespaceId(7),
        index: Index::new(1).unwrap(),
    };
    let origin = ServoUrl::parse("https://a.com/").unwrap().origin();
    assert!(!third_party::has_storage_of(forgotten, &origin, &origin));
    assert!(third_party::is_embedded(forgotten, &origin));
    assert!(third_party::blob_partition(forgotten, &origin).is_some());

    // A page that is noted has what the person allows.
    third_party::note_page(forgotten, third_party::Above::Nothing, false);
    assert!(third_party::has_storage_of(forgotten, &origin, &origin));
    assert_eq!(third_party::blob_partition(forgotten, &origin), None);
}
