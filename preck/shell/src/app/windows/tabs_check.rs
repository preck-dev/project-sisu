// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The page test of the tabs of last time with two windows (rule WN8 of
//! `docs/design/ux/windows.md`), in real windows, as three runs on one profile folder:
//!
//! * `preck-shell --check-tabs-windows` turns "the tabs of last time" on, opens page one in the
//!   first window and pages two and three in a second, waits until the file holds both, says
//!   that the check passed and waits: whoever runs it kills the process, with both windows open,
//!   so that nothing is done at a close.
//! * `--check-tabs-windows-again` must have both windows back. It closes the second, after which
//!   the file holds the first one's tab alone, and then closes the first, the last one.
//! * `--check-tabs-windows-restarted` must have that one window.
//!
//! With `--screenshot FILE` the second run saves a picture of each window as it came back
//! (`…-first.png` and `…-second.png`).

use std::path::PathBuf;

use super::check::{beside, key, ok, picture_of, titled};
use super::*;
use crate::check_tabs::{PAGES, Run as Which, TITLES};

/// What is waited for next.
#[derive(Clone, Copy, Debug)]
enum Step {
    /// The windows of this run's start are shown, each on its page.
    Start,
    /// There is a second window.
    Second,
    /// Its page two is loaded.
    Two,
    /// Its page three is loaded, in a tab of its own, and the file holds both windows.
    Three,
    /// This many more looks pass before the pictures: a picture is of what was drawn last.
    Before(u8),
    /// The picture of the window in this place is taken.
    Picture(usize),
    /// The second window is gone, and the file holds the first one's tab alone.
    Closed,
    /// The first run is done and waits for the kill, with both windows open.
    ToBeKilled,
}

pub(super) struct Run {
    which: Which,
    step: Step,
    /// The addresses of the three pages.
    pages: [String; 3],
    pictures: Option<PathBuf>,
}

impl Run {
    /// Writes the pages into the profile folder. The first run starts on the first of them.
    pub(super) fn start(
        which: Which,
        options: &mut Options,
        pictures: Option<PathBuf>,
    ) -> Result<Run, String> {
        // Every way of ending other than the last step is a failure.
        EXIT_CODE.store(1, Ordering::Relaxed);
        let folder = options
            .profile
            .as_ref()
            .ok_or("the page test of the tabs needs a profile folder")?
            .join("tab-pages");
        std::fs::create_dir_all(&folder)
            .map_err(|error| format!("the folder of the pages could not be made: {error}"))?;
        let mut pages: [String; 3] = Default::default();
        for (place, (name, contents)) in PAGES.into_iter().enumerate() {
            let path = folder.join(name);
            std::fs::write(&path, contents)
                .map_err(|error| format!("{name} could not be written: {error}"))?;
            pages[place] = Url::from_file_path(&path)
                .map_err(|()| format!("{name} has no file address"))?
                .to_string();
        }
        if which == Which::First {
            options.address = Some(pages[0].clone());
        }
        Ok(Run {
            which,
            step: Step::Start,
            pages,
            pictures,
        })
    }

    /// Whether this run turns the setting on.
    pub(super) fn is_first(&self) -> bool {
        self.which == Which::First
    }
}

/// The addresses that the file of the tabs holds, window by window.
fn kept(app: &App) -> Vec<Vec<String>> {
    app.loaded
        .borrow()
        .store
        .as_ref()
        .map(|store| {
            store
                .last_tabs()
                .iter()
                .map(|window| window.addresses())
                .collect()
        })
        .unwrap_or_default()
}

/// Whether the window holds tabs on these addresses and shows the first, titled `title`.
fn holds(app: &App, addresses: &[String], title: &str) -> bool {
    app.shown && titled(app, title) && SavedTabs::of(&app.tabs).addresses() == addresses
}

impl Windows {
    fn tabs_check_types(&mut self, id: window::Id, address: String) -> Task<Routed> {
        let typed = self.one(id, Message::AddressEdited(address));
        let go = self.one(id, Message::Command(Command::GoToAddress));
        Task::batch([typed, go])
    }

    /// Ends the run well: the last window is closed, which keeps its tabs.
    fn tabs_check_passes(&mut self) -> Task<Routed> {
        println!("preck-shell: the check passed");
        EXIT_CODE.store(0, Ordering::Relaxed);
        self.tabs_check = None;
        match self.first() {
            Some((id, _)) => self.one(id, key('w', true)),
            None => Task::none(),
        }
    }

    pub(super) fn tabs_check_picture(&mut self, picture: &Screenshot) -> Task<Routed> {
        let Some(run) = self.tabs_check.as_mut() else {
            return Task::none();
        };
        let Step::Picture(at) = run.step else {
            return Task::none();
        };
        let Some(path) = run.pictures.as_deref() else {
            return Task::none();
        };
        let what = if at == 0 { "first" } else { "second" };
        match save_screenshot(&beside(path, what), picture) {
            Ok(line) => println!("ok: {line}"),
            Err(why) => return self.check_fails(&why),
        }
        if at == 0 {
            run.step = Step::Picture(1);
            return self
                .open
                .get(1)
                .map_or_else(Task::none, |(id, _)| picture_of(*id));
        }
        run.step = Step::Closed;
        match self.open.get(1).map(|(id, _)| *id) {
            Some(second) => self.one(second, key('w', true)),
            None => Task::none(),
        }
    }

    pub(super) fn tabs_check_step(&mut self) -> Task<Routed> {
        let Some(run) = self.tabs_check.as_ref() else {
            return Task::none();
        };
        let (which, step, pages, pictures) = (
            run.which,
            run.step,
            run.pages.clone(),
            run.pictures.is_some(),
        );
        let [one, two, three] = pages.clone();
        if self.open.iter().any(|(_, app)| app.problem.is_some()) {
            return self.check_fails("the engine did not start");
        }
        let (next, task) = match (which, step, &self.open[..]) {
            (Which::First, Step::Start, [(id, a)]) if holds(a, &pages[..1], TITLES[0]) => {
                let id = *id;
                (Step::Second, self.one(id, key('n', false)))
            },
            (Which::First, Step::Second, [_, (id, b)]) if b.shown => {
                let id = *id;
                (Step::Two, self.tabs_check_types(id, two))
            },
            (Which::First, Step::Two, [_, (id, b)]) if titled(b, TITLES[1]) => {
                let id = *id;
                let opened = self.one(id, key('t', false));
                (
                    Step::Three,
                    Task::batch([opened, self.tabs_check_types(id, three)]),
                )
            },
            (Which::First, Step::Three, [(_, a), (_, b)])
                if titled(b, TITLES[2]) && kept(a) == [&pages[..1], &pages[1..]] =>
            {
                ok("the file of the tabs holds those of both windows");
                // Both stay open: whoever runs the check kills the process now.
                println!("preck-shell: the check passed");
                (Step::ToBeKilled, Task::none())
            },
            (Which::Again, Step::Start, [(_, a), (_, b)])
                if holds(a, &pages[..1], TITLES[0]) && holds(b, &pages[1..], TITLES[1]) =>
            {
                ok("both windows came back, each with its tabs");
                if pictures {
                    (Step::Before(5), Task::none())
                } else {
                    let id = self.open[1].0;
                    (Step::Closed, self.one(id, key('w', true)))
                }
            },
            (Which::Again, Step::Before(0), [(id, _), _]) => (Step::Picture(0), picture_of(*id)),
            (Which::Again, Step::Before(looks), _) if looks > 0 => {
                (Step::Before(looks - 1), Task::none())
            },
            (Which::Again, Step::Closed, [(_, a)]) if kept(a) == [&pages[..1]] => {
                ok("closing the second window took its tabs out of the file");
                return self.tabs_check_passes();
            },
            (Which::Restarted, Step::Start, [(_, a)]) if holds(a, &pages[..1], TITLES[0]) => {
                if kept(a) != [vec![one]] {
                    return self.check_fails("closing the last window did not keep its tabs");
                }
                ok("one window came back, the one that was closed last");
                return self.tabs_check_passes();
            },
            (Which::Restarted, Step::Start, [_, _, ..]) => {
                return self.check_fails("the window that was closed came back");
            },
            _ => return Task::none(),
        };
        if let Some(run) = self.tabs_check.as_mut() {
            run.step = next;
        }
        task
    }
}
