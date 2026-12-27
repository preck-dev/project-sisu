// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! An empty finalizer says that it is empty. Boa's collector counts the handles in dead values a
//! second time when a finalizer that does anything has run, and it takes every `Finalize` that
//! does not say otherwise for one that does.

#![cfg(all(feature = "boa", not(feature = "spidermonkey")))]

use std::fs;
use std::path::Path;

use js::gc::Finalize;

struct Plain;

js::impl_finalize!(Plain);

struct Generic<T>(T);

js::impl_finalize!([<T>] [where T: Clone] Generic<T>);

#[test]
fn what_impl_finalize_writes_says_that_it_is_empty() {
    assert!(Plain.finalize_is_empty());
    assert!(Generic(1).finalize_is_empty());
}

/// Most of the types that this is about are private, so their source is read. An `impl Finalize`
/// with nothing in it takes the default, which does not say that it is empty; and a
/// `run_finalizer` that calls `finalize` itself is not noted by the collector.
#[test]
fn no_finalizer_of_the_layer_is_left_unsaid_or_unnoted() {
    let mut found = Vec::new();
    look(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut found,
    );
    assert!(found.is_empty(), "{found:#?}");
}

fn look(directory: &Path, found: &mut Vec<String>) {
    for entry in fs::read_dir(directory).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            look(&path, found);
            continue;
        }
        for (index, line) in fs::read_to_string(&path).unwrap().lines().enumerate() {
            let line = line.trim();
            // A comment may name the call.
            if line.starts_with("//") {
                continue;
            }
            let empty =
                line.starts_with("impl") && line.contains("Finalize for ") && line.ends_with("{}");
            if empty || line.contains("Finalize::finalize(") {
                found.push(format!("{}:{}: {line}", path.display(), index + 1));
            }
        }
    }
}
