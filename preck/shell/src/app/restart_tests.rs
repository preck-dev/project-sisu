// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A restart brings the tabs back into their groups, both ways (rule GR11 of
//! `docs/design/ux/tab-groups.md`): with the setting "the tabs from last time", and after a
//! restart that the window asked for because the engine drew no more (rule TB12); and both ways
//! with two windows (rule WN8 of `docs/design/ux/windows.md`). The engine can be started once in
//! a process, so each run is this test program again, told by a variable what to do. It needs
//! no display.

use std::path::Path;
use std::process::Command;

use super::*;
use crate::settings::profile::change;
use crate::tab::group::Colour;
use crate::tab::saved::SavedTabs;
use crate::tab_menu::Stop;

const TEST: &str = "app::restart_tests::a_restart_brings_the_tabs_back_into_their_groups";
const RUN: &str = "PRECK_WINDOW_RESTART_RUN";
const FOLDER: &str = "PRECK_WINDOW_RESTART_FOLDER";

/// Nothing listens on the port: no page is needed.
const ONE: &str = "http://127.0.0.1:9/one";
const TWO: &str = "http://127.0.0.1:9/two";
const THREE: &str = "http://127.0.0.1:9/three";
/// The tab of the second window.
const FOUR: &str = "http://127.0.0.1:9/four";

fn kept() -> SavedTabs {
    SavedTabs {
        groups: vec![("Research".to_owned(), Colour::Teal, true)],
        tabs: vec![
            (ONE.to_owned(), None),
            (TWO.to_owned(), Some(0)),
            (THREE.to_owned(), Some(0)),
        ],
    }
}

/// The name, the colour and whether it is folded.
type Group = (String, Colour, bool);

/// The address and the group of each tab that has a page of the web.
fn groups(app: &App) -> Vec<(String, Option<Group>)> {
    let saved = SavedTabs::of(&app.tabs);
    saved
        .tabs
        .iter()
        .map(|(address, group)| (address.clone(), group.map(|at| saved.groups[at].clone())))
        .collect()
}

/// The second window of the file comes back too, its tab loaded or not as the first one's are,
/// and putting it away takes it out of what is kept.
fn second_window(app: &mut App, unloaded: bool) {
    let mut more = std::mem::take(&mut app.more_windows);
    assert_eq!(more.len(), 1);
    let (saved, waits) = more.remove(0);
    assert_eq!(waits, unloaded);
    let (mut other, _) = app.another_with(saved, waits);
    assert_eq!(SavedTabs::of(&other.tabs).addresses(), [FOUR]);
    assert_eq!(
        other.tabs.iter().any(|tab| tab.unloaded.is_some()),
        unloaded
    );
    let all = |app: &App| {
        let open = app.program.open_tabs.borrow();
        open.all()
            .iter()
            .flat_map(SavedTabs::addresses)
            .collect::<Vec<_>>()
    };
    assert_eq!(all(app), [ONE, TWO, THREE, FOUR]);
    other.put_tabs_away();
    assert_eq!(all(app), [ONE, TWO, THREE]);
}

fn one_run(run: &str, folder: &Path) {
    let options = Options {
        profile: Some(folder.to_owned()),
        ..Options::default()
    };
    let (mut app, _) = App::boot(options);
    assert!(app.engine.is_some(), "{:?}", app.problem);
    let research = Some(("Research".to_owned(), Colour::Teal, true));
    assert_eq!(
        groups(&app),
        [
            (ONE.to_owned(), None),
            (TWO.to_owned(), research.clone()),
            (THREE.to_owned(), research),
        ],
        "{run}"
    );
    if run.starts_with("two-windows") {
        second_window(&mut app, run.ends_with("after-restart"));
        return;
    }
    if run != "after-restart" {
        return;
    }
    // None of them is loaded, and putting one into a group from its menu loads none.
    let (group, _) = app.tabs.new_group(0).expect("the first tab");
    let waiting = |app: &App| app.tabs.iter().filter(|tab| tab.unloaded.is_some()).count();
    assert_eq!(waiting(&app), 3);
    let place = app
        .tabs
        .iter()
        .position(|tab| tab.unloaded.as_deref() == Some(TWO))
        .expect("the second");
    let tab = app.tabs.get(place).expect("a tab").id;
    let _ = app.open_tab_menu(place, false);
    let _ = app.tab_menu_press(Stop::AddTo(group));
    let place = app.tabs.place_of(tab).expect("still there");
    assert_eq!(app.tabs.get(place).and_then(|tab| tab.group), Some(group));
    assert_eq!(waiting(&app), 3);
    let engine = app.engine.as_ref().expect("an engine");
    let asked: Vec<String> = (0..app.tabs.len())
        .flat_map(|index| engine.requested_of(index))
        .collect();
    assert!(
        !asked
            .iter()
            .any(|url| url.starts_with("http://127.0.0.1:9/")),
        "{asked:?}"
    );
}

#[test]
fn a_restart_brings_the_tabs_back_into_their_groups() {
    if let Ok(run) = std::env::var(RUN) {
        let folder = std::env::var(FOLDER).expect("the folder");
        one_run(&run, Path::new(&folder));
        return;
    }
    for run in [
        "last-tabs",
        "after-restart",
        "two-windows-last-tabs",
        "two-windows-after-restart",
    ] {
        let folder = tempfile::tempdir().expect("a folder");
        let mut loaded = settings_window::load(Some(folder.path()), None, &Default::default());
        let mut windows = vec![kept()];
        if run.starts_with("two-windows") {
            windows.push(SavedTabs {
                groups: Vec::new(),
                tabs: vec![(FOUR.to_owned(), None)],
            });
        }
        if run.ends_with("last-tabs") {
            let asked = change(
                &settings_window::context(),
                &loaded.profile,
                "startup.open",
                "last_tabs",
            )
            .after;
            loaded.keep(&asked);
            loaded.remember_tabs(&windows);
        } else {
            loaded
                .store
                .as_ref()
                .expect("a folder")
                .write_tabs_after_restart(&windows)
                .expect("written");
        }
        let status = Command::new(std::env::current_exe().expect("this program"))
            .args(["--exact", TEST, "--nocapture"])
            .env(RUN, run)
            .env(FOLDER, folder.path())
            .status()
            .expect("run");
        assert!(status.success(), "{run}");
    }
}
