/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::collections::HashMap;
use std::num::NonZeroU64;
use std::time::Duration as StdDuration;

use base64::Engine;
use embedder_traits::resources::ResourceBytes;
use net::hsts::{HstsEntry, HstsList, HstsPreloadList};
use net_traits::IncludeSubdomains;
use net_traits::third_party::NetworkPartition;
use servo_url::ServoUrl;

#[test]
fn test_hsts_entry_is_not_expired_when_it_has_no_expires_at() {
    let entry = HstsEntry {
        host: "example.com".to_owned(),
        include_subdomains: false,
        expires_at: None,
    };

    assert!(!entry.is_expired());
}

#[test]
fn test_hsts_entry_is_expired_when_it_has_reached_its_max_age() {
    let entry = HstsEntry {
        host: "example.com".to_owned(),
        include_subdomains: false,
        expires_at: Some(NonZeroU64::new(1).unwrap()),
    };

    assert!(entry.is_expired());
}

/// What every host of a cleared site asked for goes, and nothing of another site. The list that
/// comes with the browser still holds.
#[test]
fn test_clearing_sites_forgets_what_their_hosts_asked_for() {
    let mut list = HstsList::default();
    for host in ["a.test", "www.a.test", "nota.test", "google.com"] {
        let entry = HstsEntry::new(host.to_owned(), IncludeSubdomains::NotIncluded, None);
        list.push(entry.unwrap());
    }
    list.clear_sites(&["a.test".to_owned(), "google.com".to_owned()]);
    for (host, is_secure) in [
        ("a.test", false),
        ("www.a.test", false),
        ("nota.test", true),
        ("accounts.google.com", true),
    ] {
        assert_eq!(list.is_host_secure(host), is_secure, "{host}");
    }
}

#[test]
fn test_hsts_entry_with_the_largest_max_age_is_not_expired() {
    let entry = HstsEntry::new(
        "example.com".to_owned(),
        IncludeSubdomains::NotIncluded,
        Some(StdDuration::from_secs(u64::MAX)),
    )
    .unwrap();

    assert!(!entry.is_expired());
}

#[test]
fn test_hsts_entry_cant_be_created_with_ipv6_address_as_host() {
    let entry = HstsEntry::new(
        "2001:0db8:0000:0000:0000:ff00:0042:8329".to_owned(),
        IncludeSubdomains::NotIncluded,
        None,
    );

    assert!(entry.is_none(), "able to create HstsEntry with IPv6 host");
}

#[test]
fn test_hsts_entry_cant_be_created_with_ipv4_address_as_host() {
    let entry = HstsEntry::new("4.4.4.4".to_owned(), IncludeSubdomains::NotIncluded, None);

    assert!(entry.is_none(), "able to create HstsEntry with IPv4 host");
}

#[test]
fn test_base_domain_in_entries_map() {
    let entries_map = HashMap::new();

    let mut list = HstsList {
        entries_map: entries_map,
    };

    list.push(
        HstsEntry::new(
            "servo.example.com".to_owned(),
            IncludeSubdomains::NotIncluded,
            None,
        )
        .unwrap(),
    );
    list.push(
        HstsEntry::new(
            "firefox.example.com".to_owned(),
            IncludeSubdomains::NotIncluded,
            None,
        )
        .unwrap(),
    );
    list.push(
        HstsEntry::new(
            "example.org".to_owned(),
            IncludeSubdomains::NotIncluded,
            None,
        )
        .unwrap(),
    );

    assert_eq!(list.entries_map.len(), 2);
    assert_eq!(list.entries_map.get("example.com").unwrap().len(), 2);
}

#[test]
fn test_push_entry_with_0_max_age_is_not_secure() {
    let mut entries_map = HashMap::new();
    entries_map.insert(
        "example.com".to_owned(),
        vec![
            HstsEntry::new(
                "example.com".to_owned(),
                IncludeSubdomains::NotIncluded,
                Some(StdDuration::from_secs(500000)),
            )
            .unwrap(),
        ],
    );
    let mut list = HstsList {
        entries_map: entries_map,
    };

    list.push(
        HstsEntry::new(
            "example.com".to_owned(),
            IncludeSubdomains::NotIncluded,
            Some(StdDuration::ZERO),
        )
        .unwrap(),
    );

    assert_eq!(list.is_host_secure("example.com"), false)
}

fn test_push_entry_with_0_max_age_evicts_entry_from_list() {
    let mut entries_map = HashMap::new();
    entries_map.insert(
        "example.com".to_owned(),
        vec![
            HstsEntry::new(
                "example.com".to_owned(),
                IncludeSubdomains::NotIncluded,
                Some(StdDuration::from_secs(500000)),
            )
            .unwrap(),
        ],
    );
    let mut list = HstsList {
        entries_map: entries_map,
    };

    assert_eq!(list.entries_map.get("example.com").unwrap().len(), 1);

    list.push(
        HstsEntry::new(
            "example.com".to_owned(),
            IncludeSubdomains::NotIncluded,
            Some(StdDuration::ZERO),
        )
        .unwrap(),
    );
    assert_eq!(list.entries_map.get("example.com").unwrap().len(), 0);
}

#[test]
fn test_push_entry_to_hsts_list_should_not_add_subdomains_whose_superdomain_is_already_matched() {
    let mut entries_map = HashMap::new();
    entries_map.insert(
        "example.com".to_owned(),
        vec![HstsEntry::new("example.com".to_owned(), IncludeSubdomains::Included, None).unwrap()],
    );
    let mut list = HstsList {
        entries_map: entries_map,
    };

    list.push(
        HstsEntry::new(
            "servo.example.com".to_owned(),
            IncludeSubdomains::NotIncluded,
            None,
        )
        .unwrap(),
    );

    assert_eq!(list.entries_map.get("example.com").unwrap().len(), 1)
}

#[test]
fn test_push_entry_to_hsts_list_should_add_subdomains_whose_superdomain_doesnt_include() {
    let mut entries_map = HashMap::new();
    entries_map.insert(
        "example.com".to_owned(),
        vec![
            HstsEntry::new(
                "example.com".to_owned(),
                IncludeSubdomains::NotIncluded,
                None,
            )
            .unwrap(),
        ],
    );
    let mut list = HstsList {
        entries_map: entries_map,
    };

    list.push(
        HstsEntry::new(
            "servo.example.com".to_owned(),
            IncludeSubdomains::NotIncluded,
            None,
        )
        .unwrap(),
    );

    assert_eq!(list.entries_map.get("example.com").unwrap().len(), 2)
}

#[test]
fn test_push_entry_to_hsts_list_should_update_existing_domain_entrys_include_subdomains() {
    let mut entries_map = HashMap::new();
    entries_map.insert(
        "example.com".to_owned(),
        vec![HstsEntry::new("example.com".to_owned(), IncludeSubdomains::Included, None).unwrap()],
    );
    let mut list = HstsList {
        entries_map: entries_map,
    };

    assert!(list.is_host_secure("servo.example.com"));

    list.push(
        HstsEntry::new(
            "example.com".to_owned(),
            IncludeSubdomains::NotIncluded,
            None,
        )
        .unwrap(),
    );

    assert!(!list.is_host_secure("servo.example.com"))
}

#[test]
fn test_push_entry_to_hsts_list_should_not_create_duplicate_entry() {
    let mut entries_map = HashMap::new();
    entries_map.insert(
        "example.com".to_owned(),
        vec![
            HstsEntry::new(
                "example.com".to_owned(),
                IncludeSubdomains::NotIncluded,
                None,
            )
            .unwrap(),
        ],
    );
    let mut list = HstsList {
        entries_map: entries_map,
    };

    list.push(
        HstsEntry::new(
            "example.com".to_owned(),
            IncludeSubdomains::NotIncluded,
            None,
        )
        .unwrap(),
    );

    assert_eq!(list.entries_map.get("example.com").unwrap().len(), 1)
}

#[test]
fn test_push_multiple_entrie_to_hsts_list_should_add_them_all() {
    let mut list = HstsList {
        entries_map: HashMap::new(),
    };

    assert!(!list.is_host_secure("example.com"));
    assert!(!list.is_host_secure("example.org"));

    list.push(HstsEntry::new("example.com".to_owned(), IncludeSubdomains::Included, None).unwrap());
    list.push(HstsEntry::new("example.org".to_owned(), IncludeSubdomains::Included, None).unwrap());

    assert!(list.is_host_secure("example.com"));
    assert!(list.is_host_secure("example.org"));
}

#[test]
fn test_push_entry_to_hsts_list_should_add_an_entry() {
    let mut list = HstsList {
        entries_map: HashMap::new(),
    };

    assert!(!list.is_host_secure("example.com"));

    list.push(HstsEntry::new("example.com".to_owned(), IncludeSubdomains::Included, None).unwrap());

    assert!(list.is_host_secure("example.com"));
}

#[test]
fn test_parse_hsts_preload_should_return_none_when_json_invalid() {
    let mock_preload_content = "derp".as_bytes().to_vec();
    assert!(
        HstsPreloadList::from_preload(ResourceBytes::from_vec(mock_preload_content)).is_none(),
        "invalid preload list should not have parsed"
    )
}

#[test]
fn test_parse_hsts_preload_should_decode_host_and_includes_subdomains() {
    // Generated with `fst map --sorted` on a csv of "example.com,0\nexample.org,3"
    let mock_preload_content = base64::engine::general_purpose::STANDARD
        .decode("AwAAAAAAAAAAAAAAAAAAAAAQkMQAEJfHAwABBW9jEQLNws/J0MXqwgIAAAAAAAAAJwAAAAAAAADVOFe6")
        .unwrap();
    let hsts_list =
        HstsPreloadList::from_preload(ResourceBytes::from_vec(mock_preload_content)).unwrap();

    assert_eq!(hsts_list.is_host_secure("derp"), false);
    assert_eq!(hsts_list.is_host_secure("example.com"), true);
    assert_eq!(hsts_list.is_host_secure("servo.example.com"), false);
    assert_eq!(hsts_list.is_host_secure("example.org"), true);
    assert_eq!(hsts_list.is_host_secure("servo.example.org"), true);
}

#[test]
fn test_hsts_list_with_no_entries_map_does_not_is_host_secure() {
    let hsts_list = HstsList {
        entries_map: HashMap::new(),
    };

    assert!(!hsts_list.is_host_secure("example.com"));
}

#[test]
fn test_hsts_list_with_exact_domain_entry_is_is_host_secure() {
    let mut entries_map = HashMap::new();
    entries_map.insert(
        "example.com".to_owned(),
        vec![
            HstsEntry::new(
                "example.com".to_owned(),
                IncludeSubdomains::NotIncluded,
                None,
            )
            .unwrap(),
        ],
    );

    let hsts_list = HstsList {
        entries_map: entries_map,
    };

    assert!(hsts_list.is_host_secure("example.com"));
}

#[test]
fn test_hsts_list_with_subdomain_when_include_subdomains_is_true_is_is_host_secure() {
    let mut entries_map = HashMap::new();
    entries_map.insert(
        "example.com".to_owned(),
        vec![HstsEntry::new("example.com".to_owned(), IncludeSubdomains::Included, None).unwrap()],
    );
    let hsts_list = HstsList {
        entries_map: entries_map,
    };

    assert!(hsts_list.is_host_secure("servo.example.com"));
}

#[test]
fn test_hsts_list_with_subdomain_when_include_subdomains_is_false_is_not_is_host_secure() {
    let mut entries_map = HashMap::new();
    entries_map.insert(
        "example.com".to_owned(),
        vec![
            HstsEntry::new(
                "example.com".to_owned(),
                IncludeSubdomains::NotIncluded,
                None,
            )
            .unwrap(),
        ],
    );
    let hsts_list = HstsList {
        entries_map: entries_map,
    };

    assert!(!hsts_list.is_host_secure("servo.example.com"));
}

#[test]
fn test_hsts_list_with_subdomain_when_host_is_not_a_subdomain_is_not_is_host_secure() {
    let mut entries_map = HashMap::new();
    entries_map.insert(
        "example.com".to_owned(),
        vec![HstsEntry::new("example.com".to_owned(), IncludeSubdomains::Included, None).unwrap()],
    );
    let hsts_list = HstsList {
        entries_map: entries_map,
    };

    assert!(!hsts_list.is_host_secure("servo-example.com"));
}

#[test]
fn test_hsts_list_with_subdomain_when_host_is_exact_match_is_is_host_secure() {
    let mut entries_map = HashMap::new();
    entries_map.insert(
        "example.com".to_owned(),
        vec![HstsEntry::new("example.com".to_owned(), IncludeSubdomains::Included, None).unwrap()],
    );
    let hsts_list = HstsList {
        entries_map: entries_map,
    };

    assert!(hsts_list.is_host_secure("example.com"));
}

#[test]
fn test_hsts_list_with_expired_entry_is_not_is_host_secure() {
    let mut entries_map = HashMap::new();
    entries_map.insert(
        "example.com".to_owned(),
        vec![HstsEntry {
            host: "example.com".to_owned(),
            include_subdomains: false,
            expires_at: Some(NonZeroU64::new(1).unwrap()),
        }],
    );
    let hsts_list = HstsList {
        entries_map: entries_map,
    };

    assert!(!hsts_list.is_host_secure("example.com"));
}

#[test]
fn test_preload_hsts_domains_well_formed() {
    let hsts_list = HstsPreloadList::from_servo_preload();
    assert_ne!(hsts_list.len(), 0);
}

/// A preload list of the given names. An odd id means "with its subdomains".
/// The names must be in byte order.
fn preload_list_of(entries: &[(&str, u64)]) -> HstsPreloadList {
    let mut builder = fst::MapBuilder::memory();
    for (name, id) in entries {
        builder.insert(name, *id).unwrap();
    }
    let bytes = builder.into_inner().unwrap();
    HstsPreloadList::from_preload(ResourceBytes::from_vec(bytes)).unwrap()
}

#[test]
fn test_preload_entry_for_an_ending_counts_for_every_host_under_it() {
    let list = preload_list_of(&[("dev", 1)]);

    assert!(list.is_host_secure("dev"));
    assert!(list.is_host_secure("example.dev"));
    assert!(list.is_host_secure("a.b.example.dev"));

    assert!(!list.is_host_secure("devx"));
    assert!(!list.is_host_secure("example.devx"));
    assert!(!list.is_host_secure("exampledev"));
    assert!(!list.is_host_secure("dev.example.com"));
}

#[test]
fn test_preload_entry_without_subdomains_counts_for_its_own_name_only() {
    let list = preload_list_of(&[("app", 0), ("example.com", 2)]);

    assert!(list.is_host_secure("app"));
    assert!(!list.is_host_secure("example.app"));
    assert!(list.is_host_secure("example.com"));
    assert!(!list.is_host_secure("www.example.com"));
    assert!(!list.is_host_secure("com"));
}

#[test]
fn test_shipped_preload_list_covers_hosts_under_an_ending() {
    let list = HstsPreloadList::from_servo_preload();

    for host in [
        "dev",
        "example.dev",
        "a.b.example.dev",
        "app",
        "example.app",
    ] {
        assert!(list.is_host_secure(host), "{host}");
    }
    for host in [
        "localhost",
        "a.localhost",
        "127.0.0.1",
        "192.0.2.1",
        "[::1]",
    ] {
        assert!(!list.is_host_secure(host), "{host}");
    }
}

#[test]
fn test_apply_hsts_rules_for_a_host_under_a_preloaded_ending() {
    let list = HstsList::default();
    let apply = |address: &str| {
        let mut url = ServoUrl::parse(address).unwrap();
        // The list that comes with the browser holds for whoever asks.
        list.apply_hsts_rules(&mut url, &NetworkPartition::of_nobody());
        url.into_string()
    };

    assert_eq!(apply("http://example.dev/a"), "https://example.dev/a");
    assert_eq!(apply("ws://example.dev/a"), "wss://example.dev/a");
    assert_eq!(apply("http://localhost/a"), "http://localhost/a");
    assert_eq!(apply("http://127.0.0.1/a"), "http://127.0.0.1/a");
    assert_eq!(apply("http://[::1]/a"), "http://[::1]/a");
}
