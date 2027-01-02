// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The window's wiring of the folder it keeps (issue #1126, `docs/design/ux/data-folder.md`):
//! "Delete cookies and site data on close" at the start and at the close, and what a second
//! start hands over that is no address. The engine can be started once in a process, so each
//! run is this test program again, told by a variable what to do. It needs no display.

use std::process::Command;

use super::*;
use crate::data_folder;
use crate::settings::page::{OpenAt, Stop};
use crate::settings::store::Store;
use crate::settings::tree::{Cat, Mode};

const TEST: &str = "app::kept_tests::the_window_deletes_site_data_and_refuses_what_is_no_address";
const RUN: &str = "PRECK_WINDOW_KEPT_RUN";
const FOLDER: &str = "PRECK_WINDOW_KEPT_FOLDER";

fn one_run(run: &str, folder: &Path) {
    let marker = folder.join(data_folder::WEBSITES).join("left-behind");
    let options = Options {
        profile: Some(folder.to_owned()),
        takes_second_starts: run == "second-start",
        then_open: match run {
            "after-the-screen" => vec!["two words".to_owned(), "about:blank".to_owned()],
            _ => Vec::new(),
        },
        ..Options::default()
    };
    let (mut app, _) = App::boot(options);
    assert!(app.engine.is_some(), "{:?}", app.problem);
    match run {
        // Kept at the start; the mode is switched during the run, and counts at the close.
        "switched" => {
            assert!(marker.exists(), "kept while the setting is off");
            let profile = app.loaded.borrow().profile.clone();
            app.loaded.borrow_mut().profile = profile.in_mode(Mode::PrivacyFirst);
            drop(app);
            assert!(!marker.exists(), "deleted at the close");
        },
        // What a killed window left is gone before the first page.
        "on" => assert!(!marker.exists(), "deleted at the start"),
        "second-start" => {
            let inbox = folder.join("inbox");
            std::fs::create_dir_all(&inbox).expect("made");
            for (number, text) in ["two words", "mailto:ana@example.org"].iter().enumerate() {
                std::fs::write(inbox.join(format!("{number}.open")), text).expect("handed over");
            }
            let tabs = app.tabs.len();
            let _ = app.take_second_starts();
            assert_eq!(app.tabs.len(), tabs + 2);
            let refused = app.tabs.get(tabs).expect("the first of the two");
            assert_eq!(refused.address, "two words");
            assert!(refused.notice_is_refusal(), "{:?}", refused.notice);
            // The other shows the new tab page, and nothing was asked of the engine for either.
            assert_eq!(app.tabs.active().content, Content::Start(StartPage::NewTab));
            let engine = app.engine.as_ref().expect("an engine");
            let asked: Vec<String> = (0..app.tabs.len())
                .flat_map(|index| engine.requested_of(index))
                .collect();
            assert!(
                !asked.iter().any(|url| url.contains("search.brave.com")),
                "{asked:?}"
            );
        },
        // Issue #2745: what waited for the first-run screen is in tabs of its own, in order,
        // behind the window's first, and the last is in front.
        "after-the-screen" => {
            assert_eq!(app.tabs.len(), 3);
            assert_eq!(app.tabs.get(1).expect("the first").address, "two words");
            assert_eq!(app.tabs.active().address, "about:blank");
            assert!(app.options.then_open.is_empty());
        },
        // Issue #2666: the page menu searches with the chosen engine, and only the link of an
        // engine opens its policy. The run has a proxy that nobody answers, so that nothing
        // leaves.
        "search-engine" => {
            let _ = app.open_settings(OpenAt::Menu);
            let tabs = app.tabs.len();
            let page = app.settings.as_mut().expect("the page of settings");
            page.choose("search.engine", "mojeek");
            let _ = app.settings_changed();
            assert_eq!(app.tabs.len(), tabs, "choosing opens nothing");
            let page = app.settings.as_mut().expect("the page of settings");
            page.show_category(Cat::Search);
            page.click(Stop::Details("google"));
            page.click(Stop::Policy("google"));
            let _ = app.settings_changed();
            assert_eq!(app.tabs.len(), tabs + 1);
            assert_eq!(
                app.tabs.active().address,
                "https://policies.google.com/privacy"
            );
            let facts = crate::page_menu::Facts {
                selected: Some("rust  book".to_owned()),
                ..Default::default()
            };
            let _ = app.run_page_menu(0, crate::page_menu::Action::Search, &facts);
            assert_eq!(
                app.tabs.active().address,
                "https://www.mojeek.com/search?q=rust+book"
            );
        },
        other => panic!("no run {other}"),
    }
}

#[test]
fn the_window_deletes_site_data_and_refuses_what_is_no_address() {
    if let Ok(run) = std::env::var(RUN) {
        let folder = std::env::var(FOLDER).expect("the folder");
        one_run(&run, Path::new(&folder));
        return;
    }
    let runs = [
        "switched",
        "on",
        "second-start",
        "after-the-screen",
        "search-engine",
    ];
    for run in runs {
        let folder = tempfile::tempdir().expect("a folder");
        let websites = folder.path().join(data_folder::WEBSITES);
        std::fs::create_dir_all(&websites).expect("made");
        std::fs::write(websites.join("left-behind"), "").expect("written");
        if run == "on" {
            let profile = settings_window::load(Some(folder.path()), None, &Default::default())
                .profile
                .in_mode(Mode::PrivacyFirst);
            Store::new(folder.path()).write(&profile).expect("written");
        }
        let status = Command::new(std::env::current_exe().expect("this program"))
            .args(["--exact", TEST, "--nocapture"])
            .env(RUN, run)
            .env(FOLDER, folder.path())
            .envs((run == "search-engine").then_some(("https_proxy", "http://127.0.0.1:9")))
            .status()
            .expect("started");
        assert!(status.success(), "the run {run:?} failed");
    }
}
