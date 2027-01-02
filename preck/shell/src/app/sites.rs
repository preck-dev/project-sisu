// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the window does with the tiles of the new tab page (`sites.rs`): hands it the icons of
//! the pages that were visited, pins a tab's page, and makes the tiles again when what they are
//! made from has changed. Nothing here asks the engine or anyone else for anything.

use super::tile_edit::say_if_not_written;
use super::*;
use crate::sites::Refused;
use crate::sites::edit::Control;
use crate::start_page::Stop;

impl App {
    /// The icons that the pages of visits have shown since the last time. Nothing of a private
    /// window, and nothing while the history is off.
    pub(super) fn note_icons(&mut self) {
        let mut seen = Vec::new();
        for index in 0..self.tabs.len() {
            if let Some(tab) = self.tabs.get_mut(index) {
                seen.extend(tab.take_icon());
            }
        }
        if self.kind.is_private() || !self.history.keeping {
            return;
        }
        for (address, icon) in seen {
            let written = self.sites.borrow_mut().icon_of_visit(
                &self.history.history.borrow(),
                &address,
                &icon,
                history::now(),
            );
            say_if_not_written(written);
        }
    }

    /// The history was changed, by a visit or by a person.
    pub(super) fn sites_follow_history(&mut self) {
        if self.kind.is_private() {
            return;
        }
        let written = self
            .sites
            .borrow_mut()
            .history_changed(&self.history.history.borrow());
        say_if_not_written(written);
    }

    /// "Clear browsing data" with the history.
    pub(super) fn clear_sites(&mut self) {
        say_if_not_written(self.sites.borrow_mut().clear_browsing_data());
    }

    /// The address of the page in this tab, if it can be pinned now: a page of the web or a
    /// file, not yet pinned, with room for one more, and not in a private window.
    pub(super) fn pinnable(&self, index: usize) -> Option<String> {
        let tab = self.tabs.get(index)?;
        if self.kind.is_private() || tab.content != Content::Web {
            return None;
        }
        let address = tab.page.url.clone()?;
        let mut sites = self.sites.borrow().sites().clone();
        sites.pin("", &address).ok()?;
        Some(address)
    }

    /// Pins the page of this tab, with its title as the name.
    pub(super) fn pin_tab(&mut self, index: usize) {
        let Some(address) = self.pinnable(index) else {
            return;
        };
        let name = self
            .tabs
            .get(index)
            .and_then(|tab| tab.page.title.clone())
            .unwrap_or_default();
        let (pinned, written): (Result<(), Refused>, _) = self
            .sites
            .borrow_mut()
            .edit(|sites| sites.pin(&name, &address));
        say_if_not_written(written);
        if pinned.is_ok() {
            self.tabs_said = Some(strings::SITE_PINNED.to_owned());
        }
    }

    /// Makes the tiles again, if the new tab page is shown and they are out of date.
    pub(super) fn refresh_tiles(&mut self) {
        // The keyboard is on a stop by its number, and the tiles stand in front of the others.
        // A tile is known by its address, so that it is the same site afterwards.
        let held = match self.focus {
            Focus::Stop(index) => self.page_stops().get(index).copied(),
            _ => None,
        };
        let address = match held {
            Some(Stop::Tiles(Control::Tile(index))) => {
                self.tiles.get(index).map(|tile| tile.address.clone())
            },
            _ => None,
        };
        self.rebuild_tiles();
        self.settle_tile_edit();
        let Some(mut held) = held else {
            return;
        };
        if let Some(index) = self
            .tiles
            .iter()
            .position(|tile| Some(&tile.address) == address.as_ref())
        {
            held = Stop::Tiles(Control::Tile(index));
        }
        if let Some(index) = self.stop_of(held) {
            self.focus = Focus::Stop(index);
        }
    }

    fn rebuild_tiles(&mut self) {
        if self.tabs.active().content != Content::Start(StartPage::NewTab) {
            return;
        }
        // A private window shows no site.
        if self.kind.is_private() {
            self.tiles.clear();
            return;
        }
        let often = self.history.keeping &&
            settings_window::shows_sites_often(&self.loaded.borrow().profile, &self.context);
        let sites = self.sites.borrow();
        let seen = (sites.revision(), often);
        if self.tiles_seen == Some(seen) {
            return;
        }
        let history = self.history.history.borrow();
        self.tiles = sites.tiles(often.then_some(&*history), history::now());
        self.tiles_seen = Some(seen);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::profile::change;
    use crate::sites::store::Store;
    use crate::tab::Visited;

    const SITE: &str = "https://example.org/";

    fn system() -> look::System {
        look::System {
            dark: false,
            contrast: None,
        }
    }

    fn window(folder: &std::path::Path) -> App {
        let options = Options {
            profile: Some(folder.to_owned()),
            ..Options::default()
        };
        App::without_engine(options, system()).0
    }

    /// The shown tab has visited a page of the site, and that page shows an icon.
    fn visit_with_icon(app: &mut App, path: &str, loads: u64) {
        let tab = app.tabs.active_mut();
        tab.content = Content::Web;
        tab.page.url = Some(format!("{SITE}{path}"));
        tab.page.loaded = true;
        tab.page.loads = loads;
        tab.take_visited();
        tab.page.icon = crate::site_icon::SiteIcon::new(1, 1, &[1, 2, 3, 4]);
    }

    fn icon_is_written(folder: &std::path::Path) -> bool {
        !Store::new(folder).open().icons.is_empty()
    }

    fn visit_of_an_ordinary_window(app: &mut App) {
        app.note_visits(vec![Visited::Visit {
            url: SITE.to_owned(),
            title: None,
        }]);
    }

    #[test]
    fn no_icon_of_a_private_window_or_without_history_is_written() {
        let folder = tempfile::tempdir().expect("a folder");
        let mut ordinary = window(folder.path());
        // The site is in the ordinary history, so only the kind of the window holds it back.
        visit_of_an_ordinary_window(&mut ordinary);
        let mut private = App::window_as(
            ordinary.program.clone(),
            Options::default(),
            system(),
            WindowKind::Private,
        );
        visit_with_icon(&mut private, "private", 1);
        private.note_icons();
        assert!(!icon_is_written(folder.path()), "a private window");

        ordinary.history.keeping = false;
        visit_with_icon(&mut ordinary, "off", 1);
        ordinary.note_icons();
        assert!(!icon_is_written(folder.path()), "the history is off");

        // The next visit, with the history on, is written.
        ordinary.history.keeping = true;
        visit_with_icon(&mut ordinary, "on", 2);
        ordinary.note_icons();
        assert!(icon_is_written(folder.path()));
    }

    #[test]
    fn with_the_history_or_the_switch_off_only_pinned_sites_are_shown() {
        let folder = tempfile::tempdir().expect("a folder");
        let mut app = window(folder.path());
        for _ in 0..3 {
            visit_of_an_ordinary_window(&mut app);
        }
        let (pinned, _) = app
            .sites
            .borrow_mut()
            .edit(|sites| sites.pin("Pinned", "https://pinned.example/"));
        pinned.expect("pinned");
        app.tabs.active_mut().content = Content::Start(StartPage::NewTab);
        let shown = |app: &mut App| {
            app.refresh_tiles();
            app.tiles.iter().map(|tile| tile.pinned).collect::<Vec<_>>()
        };
        assert_eq!(shown(&mut app), [true, false]);

        app.history.keeping = false;
        assert_eq!(shown(&mut app), [true], "the history is off");
        app.history.keeping = true;
        assert_eq!(shown(&mut app), [true, false]);

        let profile = change(
            &app.context,
            &app.loaded.borrow().profile,
            "new_tab.sites_often",
            "off",
        )
        .after;
        app.apply_profile(&profile);
        assert_eq!(shown(&mut app), [true], "the switch is off");
    }
}
