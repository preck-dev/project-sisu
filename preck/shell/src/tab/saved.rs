// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The tabs of last time as they are written (rules TB11 of `docs/design/ux/tabs.md` and GR11 of
//! `docs/design/ux/tab-groups.md`): one address to a line, with a line before the tabs of a group
//! and one after them. The windows are apart by an empty line (rule WN8 of
//! `docs/design/ux/windows.md`). This is text only; `settings/store.rs` has the file.

use super::group::{Colour, clean_name};
use super::{Content, Tab, Tabs};

const GROUP: &str = "#group";
const END: &str = "#end";

/// The word of a colour in the file. It is not the word a person reads, which is translated.
fn written(colour: Colour) -> &'static str {
    match colour {
        Colour::Blue => "blue",
        Colour::Green => "green",
        Colour::Orange => "orange",
        Colour::Purple => "purple",
        Colour::Pink => "pink",
        Colour::Teal => "teal",
    }
}

/// The tabs of last time.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SavedTabs {
    /// The groups: name, colour and whether it is folded.
    pub groups: Vec<(String, Colour, bool)>,
    /// The tabs in the order of the row: the address, and which of `groups` the tab is in.
    pub tabs: Vec<(String, Option<usize>)>,
}

fn colour_of(word: &str) -> Option<Colour> {
    Colour::ALL
        .into_iter()
        .find(|colour| written(*colour) == word)
}

/// The group that a line opens: `#group <tab> colour <tab> open or folded <tab> name`.
fn group_of(line: &str) -> Option<(String, Colour, bool)> {
    let mut fields = line.split('\t');
    if fields.next()? != GROUP {
        return None;
    }
    let colour = colour_of(fields.next()?)?;
    let folded = match fields.next()?.trim_end() {
        "open" => false,
        "folded" => true,
        _ => return None,
    };
    Some((
        clean_name(fields.next().unwrap_or_default()),
        colour,
        folded,
    ))
}

impl SavedTabs {
    /// What is kept of the tabs: those that show a page of the web, and the groups that have one.
    pub fn of(tabs: &Tabs) -> SavedTabs {
        let mut saved = SavedTabs::default();
        let mut ids = Vec::new();
        for tab in tabs.iter().filter(|tab| tab.content == Content::Web) {
            let Some(address) = Tab::closed_address(tab) else {
                continue;
            };
            let group = tab.group.and_then(|id| tabs.group(id)).map(|group| {
                ids.iter()
                    .position(|id| *id == group.id)
                    .unwrap_or_else(|| {
                        ids.push(group.id);
                        saved
                            .groups
                            .push((group.name.clone(), group.colour, group.folded));
                        ids.len() - 1
                    })
            });
            saved.tabs.push((address, group));
        }
        saved
    }

    pub fn is_empty(&self) -> bool {
        self.tabs.is_empty()
    }

    pub fn addresses(&self) -> Vec<String> {
        self.tabs
            .iter()
            .map(|(address, _)| address.clone())
            .collect()
    }

    /// Keeps the tabs whose address can be opened.
    pub fn retain(&mut self, opens: impl Fn(&str) -> bool) {
        self.tabs.retain(|(address, _)| opens(address));
    }

    /// The tabs that a start opens after the one in the place `shown`, which the window starts
    /// with: the address of each, and the place it is moved to once it is opened after the last,
    /// so that the row is in the order it was written in.
    pub fn others(&self, shown: usize) -> impl Iterator<Item = (usize, &str)> {
        self.tabs
            .iter()
            .enumerate()
            .filter(move |(place, _)| *place != shown)
            .map(|(place, (address, _))| (place, address.as_str()))
    }

    /// Which tab a start shows: the first that is in no folded group, and else the first, whose
    /// group is then opened.
    pub fn shown_at_start(&self) -> usize {
        self.tabs
            .iter()
            .position(|(_, group)| {
                !group
                    .and_then(|at| self.groups.get(at))
                    .is_some_and(|(_, _, folded)| *folded)
            })
            .unwrap_or(0)
    }

    pub fn text(&self) -> String {
        let mut lines = Vec::new();
        let mut within = None;
        for (address, group) in &self.tabs {
            if *group != within {
                if within.is_some() {
                    lines.push(END.to_owned());
                }
                if let Some((name, colour, folded)) = group.and_then(|at| self.groups.get(at)) {
                    lines.push(format!(
                        "{GROUP}\t{}\t{}\t{}",
                        written(*colour),
                        if *folded { "folded" } else { "open" },
                        clean_name(name),
                    ));
                }
                within = *group;
            }
            lines.push(address.clone());
        }
        if within.is_some() {
            lines.push(END.to_owned());
        }
        lines.push(String::new());
        lines.join("\n")
    }

    /// Reads the text. A line that starts with `#` and is not understood is passed over, so that
    /// the addresses are still opened.
    pub fn read(text: &str) -> SavedTabs {
        let mut saved = SavedTabs::default();
        let mut within = None;
        // A group is kept only once a tab is in it.
        let mut opened = None;
        for line in text.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with('#') {
                // Only the two lines of a group end one, a broken `#group` line too: any other
                // line is passed over.
                if trimmed == END || trimmed.split_whitespace().next() == Some(GROUP) {
                    within = None;
                    // The name may be empty, so the line's last tab character is not trimmed
                    // away.
                    opened = group_of(line);
                }
            } else if !trimmed.is_empty() {
                if let Some(group) = opened.take() {
                    saved.groups.push(group);
                    within = Some(saved.groups.len() - 1);
                }
                saved.tabs.push((trimmed.to_owned(), within));
            }
        }
        saved
    }
}

/// The text of the file for the tabs of every window: an empty line stands between two windows,
/// so that a build from before there were several reads them as one. A window with no tab to keep
/// is left out.
pub fn text_of_windows(windows: &[SavedTabs]) -> String {
    windows
        .iter()
        .filter(|window| !window.is_empty())
        .map(SavedTabs::text)
        .collect::<Vec<_>>()
        .join("\n")
}

/// The tabs of each window that the text holds; see [`text_of_windows`].
pub fn read_windows(text: &str) -> Vec<SavedTabs> {
    let lines: Vec<&str> = text.lines().collect();
    lines
        .split(|line| line.trim().is_empty())
        .map(|window| SavedTabs::read(&window.join("\n")))
        .filter(|window| !window.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab(address: &str, group: Option<usize>) -> (String, Option<usize>) {
        (address.to_owned(), group)
    }

    fn two_groups() -> SavedTabs {
        SavedTabs {
            groups: vec![
                ("Research".to_owned(), Colour::Blue, false),
                (String::new(), Colour::Teal, true),
            ],
            tabs: vec![
                tab("https://example.org/", None),
                tab("https://example.org/one", Some(0)),
                tab("https://example.org/two", Some(0)),
                tab("https://example.org/three", Some(1)),
                tab("https://example.org/four", None),
            ],
        }
    }

    #[test]
    fn groups_are_written_round_their_tabs_and_read_back() {
        let saved = two_groups();
        assert_eq!(
            saved.text(),
            "https://example.org/\n\
             #group\tblue\topen\tResearch\n\
             https://example.org/one\n\
             https://example.org/two\n\
             #end\n\
             #group\tteal\tfolded\t\n\
             https://example.org/three\n\
             #end\n\
             https://example.org/four\n"
        );
        assert_eq!(SavedTabs::read(&saved.text()), saved);
        // With the line ends of Windows.
        assert_eq!(SavedTabs::read(&saved.text().replace('\n', "\r\n")), saved);
        // Every colour comes back.
        for colour in Colour::ALL {
            let one = SavedTabs {
                groups: vec![("x".to_owned(), colour, false)],
                tabs: vec![tab("https://example.org/", Some(0))],
            };
            assert_eq!(SavedTabs::read(&one.text()), one);
        }
    }

    #[test]
    fn a_file_from_before_groups_is_read_as_it_was() {
        let saved = SavedTabs::read(" https://example.org/ \n\nhttps://example.net/\n");
        assert_eq!(saved.groups, []);
        assert_eq!(
            saved.tabs,
            [
                tab("https://example.org/", None),
                tab("https://example.net/", None)
            ]
        );
    }

    #[test]
    fn the_windows_are_apart_by_an_empty_line_and_read_back() {
        let one = SavedTabs {
            groups: Vec::new(),
            tabs: vec![tab("https://one.example/", None)],
        };
        let windows = [two_groups(), SavedTabs::default(), one.clone()];
        let text = text_of_windows(&windows);
        assert_eq!(text, format!("{}\n{}", two_groups().text(), one.text()));
        assert_eq!(read_windows(&text), [two_groups(), one.clone()]);
        // With the line ends of Windows.
        assert_eq!(
            read_windows(&text.replace('\n', "\r\n")),
            [two_groups(), one.clone()]
        );
        // A build from before reads the same text as one window.
        assert_eq!(SavedTabs::read(&text).tabs.len(), 6);
        // One window is written as it always was.
        assert_eq!(text_of_windows(std::slice::from_ref(&one)), one.text());
        assert!(read_windows("").is_empty());
        assert_eq!(text_of_windows(&[SavedTabs::default()]), "");
    }

    #[test]
    fn a_line_that_is_not_understood_is_passed_over_and_the_addresses_are_kept() {
        for broken in [
            "#group",
            "#group\tred\topen\tName",
            "#group\tblue\tshut\tName",
            "#group blue open Name",
            "#else",
        ] {
            let saved = SavedTabs::read(&format!("{broken}\nhttps://example.org/\n#end\n"));
            assert_eq!(saved.groups, [], "{broken}");
            assert_eq!(saved.tabs, [tab("https://example.org/", None)], "{broken}");
        }
        // A group with no tab is none, and one that is not ended ends where the next starts.
        let saved = SavedTabs::read(
            "#group\tpink\topen\tEmpty\n#end\n\
             #group\tblue\topen\tA\nhttps://a.example/\n\
             #group\tgreen\topen\tB\nhttps://b.example/\n#end\nhttps://c.example/\n",
        );
        assert_eq!(
            saved.groups,
            [
                ("A".to_owned(), Colour::Blue, false),
                ("B".to_owned(), Colour::Green, false)
            ]
        );
        assert_eq!(
            saved.tabs,
            [
                tab("https://a.example/", Some(0)),
                tab("https://b.example/", Some(1)),
                tab("https://c.example/", None)
            ]
        );
    }

    #[test]
    fn a_line_that_is_not_understood_does_not_end_the_group_it_stands_in() {
        // Before the first tab of the group, and between two of its tabs.
        let saved = SavedTabs::read(
            "#group\tblue\topen\tA\n#else\nhttps://a.example/\n#groups\nhttps://b.example/\n#end\n",
        );
        assert_eq!(saved.groups, [("A".to_owned(), Colour::Blue, false)]);
        assert_eq!(
            saved.tabs,
            [
                tab("https://a.example/", Some(0)),
                tab("https://b.example/", Some(0))
            ]
        );
        // A broken line of a group does end the one before it.
        let saved = SavedTabs::read(
            "#group\tblue\topen\tA\nhttps://a.example/\n#group\tred\topen\tB\nhttps://b.example/\n",
        );
        assert_eq!(
            saved.tabs,
            [
                tab("https://a.example/", Some(0)),
                tab("https://b.example/", None)
            ]
        );
    }

    #[test]
    fn a_start_shows_the_first_tab_that_is_in_no_folded_group() {
        let mut saved = two_groups();
        assert_eq!(saved.shown_at_start(), 0);
        saved.tabs.remove(0);
        assert_eq!(saved.shown_at_start(), 0);
        saved.groups[0].2 = true;
        assert_eq!(saved.shown_at_start(), 3);
        // Every written tab is folded: the first, whose group the window opens.
        saved.tabs.pop();
        assert_eq!(saved.shown_at_start(), 0);
        assert_eq!(SavedTabs::default().shown_at_start(), 0);
    }

    #[test]
    fn the_tabs_are_opened_round_the_shown_one_in_the_order_they_were_written() {
        let saved = two_groups();
        for shown in 0..saved.tabs.len() {
            let mut row = vec![saved.tabs[shown].0.clone()];
            for (place, address) in saved.others(shown) {
                row.push(address.to_owned());
                let opened = row.pop().expect("the one just opened");
                row.insert(place, opened);
            }
            assert_eq!(row, saved.addresses(), "{shown}");
        }
    }

    #[test]
    fn only_pages_of_the_web_and_their_groups_are_written() {
        let mut tabs = Tabs::default();
        let web = |address: &str| Tab {
            content: Content::Web,
            address: address.to_owned(),
            ..Tab::default()
        };
        // The first tab stays the new tab page, alone in a group: neither is written.
        tabs.new_group(0);
        tabs.open(Tab {
            content: Content::Settings,
            ..Tab::default()
        });
        let one = tabs.open(web("https://one.example/"));
        let two = tabs.open(web("https://two.example/"));
        let (id, _) = tabs.new_group(two).expect("made");
        tabs.rename_group(id, "Two");
        let saved = SavedTabs::of(&tabs);
        assert_eq!(saved.groups, [("Two".to_owned(), Colour::Orange, false)]);
        assert_eq!(
            saved.tabs,
            [
                tab("https://one.example/", None),
                tab("https://two.example/", Some(0))
            ]
        );
        tabs.add_to_group(one, id);
        assert_eq!(SavedTabs::of(&tabs).groups.len(), 1);
        assert!(!saved.is_empty());
        assert!(SavedTabs::of(&Tabs::default()).is_empty());
    }
}
