// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the tree of the settings page is made of: the seven categories, the things in them, the
//! two protection modes, and what a build shows of it all (`docs/design/ux/settings.md`, sections
//! 3.3, 4 and 5).

use super::data::THINGS;
use crate::strings::settings as words;

/// The seven categories, in the order of section 5.9 of the UX direction (rule EL3).
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Cat {
    General,
    Privacy,
    Search,
    Appearance,
    Keyboard,
    Accessibility,
    About,
}

impl Cat {
    pub const ALL: [Cat; 7] = [
        Cat::General,
        Cat::Privacy,
        Cat::Search,
        Cat::Appearance,
        Cat::Keyboard,
        Cat::Accessibility,
        Cat::About,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Cat::General => words::CAT_GENERAL,
            Cat::Privacy => words::CAT_PRIVACY,
            Cat::Search => words::CAT_SEARCH,
            Cat::Appearance => words::CAT_APPEARANCE,
            Cat::Keyboard => words::CAT_KEYBOARD,
            Cat::Accessibility => words::CAT_ACCESSIBILITY,
            Cat::About => words::CAT_ABOUT,
        }
    }

    /// The one sentence under the category's title.
    pub fn says(self) -> &'static str {
        match self {
            Cat::General => words::GENERAL_PAGE_SAYS,
            Cat::Privacy => words::PRIVACY_PAGE_SAYS,
            Cat::Search => words::SEARCH_PAGE_SAYS,
            Cat::Appearance => words::APPEARANCE_PAGE_SAYS,
            Cat::Keyboard => words::KEYBOARD_PAGE_SAYS,
            Cat::Accessibility => words::ACCESSIBILITY_PAGE_SAYS,
            Cat::About => words::ABOUT_PAGE_SAYS,
        }
    }

    pub fn index(self) -> usize {
        Cat::ALL
            .iter()
            .position(|cat| *cat == self)
            .expect("every category is in the list")
    }
}

/// What a thing is (the tree of section 3.3).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    /// One stored value.
    Setting,
    /// A stored list that a person can shorten.
    List,
    /// A button that does something.
    Action,
    /// A fact that is shown.
    Line,
    /// A button that opens a page.
    Page,
}

/// How a thing is drawn and used (rule EE6).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Control {
    Switch,
    /// A list that opens, for a choice among a few named values.
    Choice,
    Folder,
    /// The folder where what the person does is kept (`data_folder.rs`), with a button that
    /// opens it; a sentence and no button where nothing is kept.
    DataFolder,
    /// The place that sites that are allowed to know the location are told: the state of it, a
    /// button that opens a field for coordinates, and what is typed in it (`place.rs`).
    Place,
    List,
    Button,
    Line,
    Keys,
}

/// What "Put all settings back" does with a thing (section 7.4, rule ER3).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Back {
    /// Put back to its usual value.
    Usual,
    /// Put back to the value of the mode that is on.
    Mode,
    /// Left alone, unless the box of rule ER6 is ticked.
    Access,
    /// One of the two checks: left alone where it is off by default (rule EU6).
    Checks,
    /// Left alone.
    Kept,
    /// Nothing to put back.
    Nothing,
}

/// The usual value of a thing (rule EE4).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Usual {
    /// None: the person chose it (the mode).
    None,
    /// The same in both modes.
    Same(&'static str),
    /// The mode gives it.
    Mode {
        user_friendly: &'static str,
        privacy_first: &'static str,
    },
    /// A list, empty.
    Empty,
}

/// One entry of the tree.
#[derive(Debug)]
pub struct Thing {
    /// The name (rule EN1), or a plain name for what has none.
    pub id: &'static str,
    pub cat: Cat,
    pub group: &'static str,
    pub kind: Kind,
    pub control: Control,
    pub name: &'static str,
    /// The one sentence (rule EE2).
    pub says: &'static str,
    /// The lines it can show under itself.
    pub extra: &'static [&'static str],
    /// A second line that is always there (rule EG2).
    pub always: &'static [&'static str],
    /// What a line "What is sent" folds away (rule EF5).
    pub folded: &'static [&'static str],
    /// `(stored value, words)`.
    pub values: &'static [(&'static str, &'static str)],
    pub usual: Usual,
    pub no_usual: bool,
    /// Any text is a value (a folder, an engine).
    pub free: bool,
    /// What leaves the computer because of it (rule EE3).
    pub leaves: &'static str,
    pub sent: bool,
    /// Other words that find it (rule EF4).
    pub words: &'static [&'static str],
    pub back: Back,
    /// In no build yet (section 3.3).
    pub hidden: bool,
    /// One of the two checks (`check now` too).
    pub check: bool,
}

/// The two protection modes (section 2).
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Mode {
    UserFriendly,
    PrivacyFirst,
}

impl Mode {
    pub const ALL: [Mode; 2] = [Mode::UserFriendly, Mode::PrivacyFirst];

    /// The stored value (section 11.2).
    pub fn id(self) -> &'static str {
        match self {
            Mode::UserFriendly => "user-friendly",
            Mode::PrivacyFirst => "privacy-first",
        }
    }

    pub fn from_id(id: &str) -> Option<Mode> {
        Mode::ALL.into_iter().find(|mode| mode.id() == id)
    }

    pub fn name(self) -> &'static str {
        match self {
            Mode::UserFriendly => words::MODE_UF,
            Mode::PrivacyFirst => words::MODE_PF,
        }
    }

    pub fn other(self) -> Mode {
        match self {
            Mode::UserFriendly => Mode::PrivacyFirst,
            Mode::PrivacyFirst => Mode::UserFriendly,
        }
    }
}

/// The settings that a mode gives a value to, which are on the page (rule EP4). Cookies of
/// embedded sites are not one: they are refused in both modes (issue #2390).
pub const MODE_SETTINGS: [&str; 2] = ["site_data.clear_on_close", "connections.https_only"];

/// The two checks of own requests (rule EA1: the file fixes these two, and no others).
pub const CHECKS: [&str; 2] = ["updates.automatic", "blocking.update_lists"];

/// The thing with this name.
pub fn thing(id: &str) -> &'static Thing {
    THINGS
        .iter()
        .find(|thing| thing.id == id)
        .unwrap_or_else(|| panic!("no such thing: {id}"))
}

/// Every thing that some build shows, in the order of the page.
pub fn shown_things() -> impl Iterator<Item = &'static Thing> {
    THINGS.iter().filter(|thing| !thing.hidden)
}

impl Thing {
    /// The usual value of a setting in a mode (rule EE4).
    pub fn usual_in(&self, mode: Mode) -> Option<&'static str> {
        match self.usual {
            Usual::None | Usual::Empty => None,
            Usual::Same(value) => Some(value),
            Usual::Mode {
                user_friendly,
                privacy_first,
            } => Some(match mode {
                Mode::UserFriendly => user_friendly,
                Mode::PrivacyFirst => privacy_first,
            }),
        }
    }

    /// The words for a stored value; a free value is its own words.
    pub fn words_of<'a>(&self, value: &'a str) -> &'a str
    where
        'static: 'a,
    {
        self.values
            .iter()
            .find(|(stored, _)| *stored == value)
            .map_or(value, |(_, words)| *words)
    }

    /// Whether anything can leave the computer because of it (rules EE3 and EF11).
    pub fn can_leave(&self) -> bool {
        let nothing = self.leaves == "Nothing" ||
            self.leaves.starts_with("Nothing.") ||
            self.leaves.starts_with("Nothing:") ||
            self.leaves
                .starts_with("Nothing because of the setting. With");
        !nothing
    }

    /// Whether the browser itself sends something because of it, and not only what a site gets or
    /// can find out (rule EE3).
    pub fn sent_by_browser(&self) -> bool {
        self.sent ||
            [
                "startup.open",
                "blocking.enabled",
                "blocking.off_for_sites",
                "clear data",
            ]
            .contains(&self.id)
    }

    /// The name with the engine's name in its place (rule EF3).
    pub fn name_with(&self, engine: &str) -> String {
        words::fill(self.name, &[("engine", engine)])
    }

    pub fn says_with(&self, engine: &str) -> String {
        words::fill(self.says, &[("engine", engine)])
    }

    pub fn is_setting(&self) -> bool {
        self.kind == Kind::Setting
    }

    pub fn is_check(&self) -> bool {
        CHECKS.contains(&self.id)
    }
}

/// What a build can do, and so what it shows (rule EE10). A thing is on the page only where the
/// browser does what it says.
#[derive(Clone, Debug)]
pub struct Build {
    shows: Shows,
    /// A copy that someone else updates (rule UO8 of own requests): it has neither the switch
    /// for updates nor "Check now".
    pub packaged: bool,
}

#[derive(Clone, Debug)]
enum Shows {
    /// Everything that some build shows: what the specification's model shows, and what the
    /// tests of its tables use.
    Everything,
    These(&'static [&'static str]),
}

impl Build {
    /// Every thing that some build shows.
    pub fn everything() -> Build {
        Build {
            shows: Shows::Everything,
            packaged: false,
        }
    }

    /// Only these things.
    pub fn only(ids: &'static [&'static str]) -> Build {
        Build {
            shows: Shows::These(ids),
            packaged: false,
        }
    }

    pub fn with_packaged(mut self, packaged: bool) -> Build {
        self.packaged = packaged;
        self
    }

    /// Whether the build can say this line of a thing (rule EE10 reaches lines too). The line
    /// that tabs come back after an update or a crash (rule EG2) is said only where they do: this
    /// build has no updater and brings no tab back after a crash.
    pub fn says(&self, line: &str) -> bool {
        match self.shows {
            Shows::Everything => true,
            Shows::These(_) => line != words::STARTUP_NOTE,
        }
    }

    /// Whether the build carries out what the thing says.
    pub fn carries(&self, thing: &Thing) -> bool {
        if thing.hidden {
            return false;
        }
        match self.shows {
            Shows::Everything => true,
            Shows::These(ids) => ids.contains(&thing.id),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_seven_categories_are_those_of_the_ux_direction_in_its_order() {
        let names: Vec<&str> = Cat::ALL.iter().map(|cat| cat.name()).collect();
        assert_eq!(
            names,
            [
                "General",
                "Privacy and protection",
                "Search",
                "Appearance",
                "Keyboard",
                "Accessibility",
                "About"
            ]
        );
    }

    #[test]
    fn every_thing_has_a_name_and_a_specification_that_asks_for_it() {
        assert_eq!(THINGS.len(), 56);
        for thing in THINGS.iter() {
            assert!(!thing.name.is_empty(), "{}", thing.id);
        }
    }

    #[test]
    fn fifty_four_things_have_a_place_in_some_build() {
        // Thirty-seven settings, seven lists and ten lines, buttons and pages (section 3.3).
        assert_eq!(shown_things().count(), 54);
        assert_eq!(
            shown_things()
                .filter(|thing| thing.kind == Kind::Setting)
                .count(),
            37
        );
        assert_eq!(
            shown_things()
                .filter(|thing| thing.kind == Kind::List)
                .count(),
            7
        );
    }

    #[test]
    fn twenty_four_things_can_send_something_or_tell_a_site_something() {
        assert_eq!(shown_things().filter(|thing| thing.can_leave()).count(), 24);
    }

    #[test]
    fn a_mode_gives_values_to_two_settings_that_are_on_the_page() {
        for id in MODE_SETTINGS {
            let setting = thing(id);
            assert!(
                matches!(setting.usual, Usual::Mode { .. }),
                "{id} is not a setting of the mode"
            );
            assert_ne!(
                setting.usual_in(Mode::UserFriendly),
                setting.usual_in(Mode::PrivacyFirst)
            );
        }
    }

    #[test]
    fn no_other_setting_differs_between_the_modes() {
        // Rule EE4: the two columns of the tables are the same except for the mode's settings.
        for thing in shown_things().filter(|thing| thing.is_setting()) {
            if MODE_SETTINGS.contains(&thing.id) || thing.id == "protection.mode" {
                continue;
            }
            assert_eq!(
                thing.usual_in(Mode::UserFriendly),
                thing.usual_in(Mode::PrivacyFirst),
                "{}",
                thing.id
            );
        }
    }

    #[test]
    fn every_usual_value_is_one_of_the_values() {
        for thing in shown_things().filter(|thing| thing.is_setting() && !thing.free) {
            for mode in Mode::ALL {
                if let Some(value) = thing.usual_in(mode) {
                    assert!(
                        thing.values.iter().any(|(stored, _)| *stored == value),
                        "{}: {value}",
                        thing.id
                    );
                }
            }
        }
    }

    #[test]
    fn a_build_shows_what_it_carries_and_never_what_is_in_no_build() {
        let all = Build::everything();
        assert!(all.carries(thing("blocking.enabled")));
        assert!(!all.carries(thing("fingerprinting.protection")));
        assert!(!all.carries(thing("protected video")));
        let some = Build::only(&["blocking.enabled"]);
        assert!(some.carries(thing("blocking.enabled")));
        assert!(!some.carries(thing("startup.open")));
    }
}
