// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A process speaks of the animation frame providers of the workers that it registered, and a page
//! has no more than its share of them (#1600).

use std::sync::Arc;

use preck_broker::{
    MOST_ANIMATION_PROVIDERS_OF_A_PAGE, MOST_ANIMATION_PROVIDERS_OF_A_PROCESS, ProcessRecord,
    constellation,
};
use servo_base::generic_channel::channel;
use servo_base::id::{Index, PipelineId, PipelineNamespaceId, TEST_WEBVIEW_ID, WorkerId};
use servo_constellation_traits::ScriptToConstellationMessage as M;
// The list of public suffixes is read through the resource reader, as in the engine.
use servo_default_resources as _;
use servo_url::ServoUrl;
use uuid::Uuid;

fn page(index: u32) -> PipelineId {
    PipelineId {
        namespace_id: PipelineNamespaceId(2),
        index: Index::new(index).expect("an index"),
    }
}

/// A process with two pages of one site.
fn process() -> Arc<ProcessRecord> {
    let record = ProcessRecord::quiet("test");
    let url = ServoUrl::parse("http://www.own.example/page.html").expect("an address");
    record.hold_url(&url);
    record.hold_pipeline(page(1), TEST_WEBVIEW_ID, &url);
    record.hold_pipeline(page(2), TEST_WEBVIEW_ID, &url);
    record
}

fn worker() -> WorkerId {
    WorkerId(Uuid::new_v4())
}

fn register(worker: WorkerId) -> M {
    M::RegisterWorkerAnimationFrameProvider(worker, channel().expect("a channel").0)
}

fn set_going(worker: WorkerId) -> M {
    M::ChangeWorkerAnimationFrameProviderState(worker, true)
}

fn take_away(worker: WorkerId) -> M {
    M::UnregisterWorkerAnimationFrameProvider(worker)
}

/// Whether the gate passes `message` of `record`, sent for `sender`. A refusal must be counted.
fn passes(record: &Arc<ProcessRecord>, sender: PipelineId, message: M) -> bool {
    let before = record.refused();
    let passed = constellation::rule(record, (TEST_WEBVIEW_ID, sender, message)).is_some();
    assert_eq!(record.refused(), before + usize::from(!passed));
    passed
}

#[test]
fn a_process_speaks_of_the_provider_that_it_registered_for_that_page() {
    let (record, mine) = (process(), worker());
    assert!(!passes(&record, page(1), set_going(mine)), "not registered");
    assert!(!passes(&record, page(1), take_away(mine)), "not registered");
    assert!(passes(&record, page(1), register(mine)));
    assert!(passes(&record, page(1), register(mine)), "once more");
    assert!(passes(&record, page(1), set_going(mine)));
    assert!(!passes(&record, page(2), set_going(mine)), "another page");
    assert!(!passes(&record, page(2), take_away(mine)), "another page");
    // Nor may it be registered for a second page: the constellation keeps the first.
    assert!(!passes(&record, page(2), register(mine)), "another page");
    assert!(passes(&record, page(1), set_going(mine)), "still noted");
    assert!(passes(&record, page(1), take_away(mine)));
    assert!(!passes(&record, page(1), set_going(mine)), "taken away");
    assert!(passes(&record, page(2), register(mine)), "free again");
}

#[test]
fn the_number_of_another_processs_worker_is_refused_until_it_is_free() {
    let (owner, other, theirs) = (process(), process(), worker());
    assert!(passes(&owner, page(1), register(theirs)));
    assert!(!passes(&other, page(1), register(theirs)));
    assert!(!passes(&other, page(1), set_going(theirs)));
    assert!(!passes(&other, page(1), take_away(theirs)));

    // Taken away by its owner.
    assert!(passes(&owner, page(1), take_away(theirs)));
    assert!(passes(&other, page(1), register(theirs)));
    assert!(passes(&other, page(1), take_away(theirs)));

    // The owner's page has gone.
    assert!(passes(&owner, page(2), register(theirs)));
    owner.release_pipeline(page(2));
    assert!(passes(&other, page(1), register(theirs)));
    assert!(passes(&other, page(1), take_away(theirs)));

    // The owner's process has ended.
    assert!(passes(&owner, page(1), register(theirs)));
    owner.close();
    assert!(passes(&other, page(1), register(theirs)));
}

#[test]
fn what_an_ended_process_still_had_to_say_of_its_providers_is_not_refused() {
    let (record, mine) = (process(), worker());
    assert!(passes(&record, page(1), register(mine)));
    record.close();
    assert!(passes(&record, page(1), set_going(mine)));
    assert!(passes(&record, page(1), take_away(mine)));
    // One whose registration is read only now.
    let late = worker();
    assert!(passes(&record, page(1), register(late)));
    assert!(passes(&record, page(1), set_going(late)));
    assert!(passes(&process(), page(1), register(late)), "not kept");

    // One that another process has since is not the ended one's.
    let (other, theirs) = (process(), worker());
    assert!(passes(&other, page(1), register(theirs)));
    assert!(!passes(&record, page(1), set_going(theirs)));
}

#[test]
fn what_the_workers_of_a_page_that_has_just_gone_still_say_is_not_refused() {
    let (record, mine) = (process(), worker());
    assert!(passes(&record, page(1), register(mine)));
    record.release_pipeline(page(1));
    assert!(passes(&record, page(1), set_going(mine)));
    assert!(passes(&record, page(1), take_away(mine)));
    let late = worker();
    assert!(passes(&record, page(1), register(late)));
    assert!(passes(&record, page(1), set_going(late)));

    // The numbers are free, and what another process has since is not the page's.
    let other = process();
    assert!(passes(&other, page(1), register(late)), "not kept");
    assert!(!passes(&record, page(1), set_going(late)));
}

#[test]
fn a_page_that_has_just_gone_takes_nothing_from_another_page() {
    let record = process();
    let first = worker();
    assert!(passes(&record, page(2), register(first)));
    for _ in 1..MOST_ANIMATION_PROVIDERS_OF_A_PAGE {
        assert!(passes(&record, page(2), register(worker())));
    }
    assert!(!passes(&record, page(2), register(worker())));

    record.release_pipeline(page(1));
    assert!(!passes(&record, page(1), set_going(first)));
    assert!(!passes(&record, page(1), take_away(first)));
    assert!(!passes(&record, page(2), register(worker())), "no room");
    assert!(passes(&record, page(2), set_going(first)), "still noted");
    assert!(!passes(&process(), page(1), register(first)), "still taken");
}

#[test]
fn a_page_has_no_more_providers_than_its_share() {
    let record = process();
    let first = worker();
    assert!(passes(&record, page(1), register(first)));
    for _ in 1..MOST_ANIMATION_PROVIDERS_OF_A_PAGE {
        assert!(passes(&record, page(1), register(worker())));
    }
    assert!(!passes(&record, page(1), register(worker())));
    assert!(passes(&record, page(1), register(first)), "one that it has");
    assert!(passes(&record, page(2), register(worker())), "another page");
    assert!(passes(&record, page(1), take_away(first)));
    assert!(passes(&record, page(1), register(worker())), "room again");
}

#[test]
fn a_process_has_no_more_providers_than_its_share() {
    let record = process();
    let url = ServoUrl::parse("http://www.own.example/page.html").expect("an address");
    let full_pages =
        (MOST_ANIMATION_PROVIDERS_OF_A_PROCESS / MOST_ANIMATION_PROVIDERS_OF_A_PAGE) as u32;
    for index in 1..=full_pages + 1 {
        record.hold_pipeline(page(index), TEST_WEBVIEW_ID, &url);
    }
    let first = worker();
    assert!(passes(&record, page(1), register(first)));
    for index in 1..MOST_ANIMATION_PROVIDERS_OF_A_PROCESS {
        let of = page(1 + (index / MOST_ANIMATION_PROVIDERS_OF_A_PAGE) as u32);
        assert!(passes(&record, of, register(worker())), "{index}");
    }
    // A page with room of its own.
    let empty = page(full_pages + 1);
    assert!(!passes(&record, empty, register(worker())));
    assert!(passes(&record, page(1), register(first)), "one that it has");
    assert!(
        passes(&process(), page(1), register(worker())),
        "another process"
    );
    assert!(passes(&record, page(1), take_away(first)));
    assert!(passes(&record, empty, register(worker())), "room again");
}
