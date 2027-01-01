// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the settings page shows, as a flat list of items in the order of reading (sections 3.1
//! and 13 of `docs/design/ux/settings.md`). The window draws this list (`settings_view.rs`), and
//! the accessibility tree is made from it (`access.rs`), so that what is drawn and what is said
//! to a screen reader cannot differ (rules ED1 to ED6).

use super::page::{ListButton, Page, ServerField, Stop};
use super::proxy;
use super::tree::{Cat, Control, Mode, Thing};
use super::window::{EXCEPTED, POPUPS};
use crate::search_engines;
use crate::strings::{location as location_words, settings as words};

/// Where an item stands on the page (rule EL2).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Region {
    /// The heading, the search field and the button beside it.
    Top,
    /// The list of categories.
    Side,
    /// The category that is shown, or the results of a search, or a question.
    Main,
}

/// What a press or a click on an item does.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Act {
    None,
    /// The keyboard goes to the stop, and a button is pressed.
    Press(Stop),
    Category(Cat),
    /// A value is chosen in a list that opens, or one of the two modes.
    Choose(&'static str, String),
    /// A button inside a list of sites, of answers or of commands.
    InList(&'static str, ListButton),
    /// A town that the field of the place found, by its place among them.
    Town(usize),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    /// The page: a document named "Settings".
    Document,
    Heading(u8),
    /// A line of text that is not a control.
    Text,
    /// A line that is said without moving the keyboard (rule ED5).
    Status,
    /// The search field.
    Search,
    Button,
    /// The list of categories, and one entry of it.
    Categories,
    Category {
        selected: bool,
    },
    Switch {
        on: bool,
    },
    /// A list that opens; `open` is whether its values are shown.
    Choice {
        open: bool,
    },
    /// A value in a list that is open.
    Option {
        current: bool,
        moved: bool,
    },
    /// The two modes: a group of which one is chosen, and one of them.
    ModeGroup,
    Mode {
        chosen: bool,
        moved: bool,
    },
    /// "Details": a button that shows and hides what is said of something.
    Disclosure {
        open: bool,
    },
    /// A list of sites, of answers or of commands, and a row of one.
    List,
    Row,
    CheckBox {
        ticked: bool,
    },
    /// A question (rule ED6).
    Dialog,
    /// The field of "Add a site".
    Field,
    Group,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Item {
    pub depth: u8,
    pub region: Region,
    pub kind: Kind,
    /// The name that a screen reader reads.
    pub name: String,
    /// The words drawn, where they are not the name (a button "Remove" is named "Remove
    /// example.org").
    pub label: String,
    /// Its sentence and the lines under it: what a screen reader is given as its description (rule
    /// ED3).
    pub description: Vec<String>,
    /// The value, in words.
    pub value: String,
    /// The stop of the keyboard that this item is, or is in.
    pub stop: Option<Stop>,
    /// For a button inside a list: its place among the list's buttons.
    pub inside: Option<usize>,
    pub act: Act,
    /// Its place among those of its kind, counted from one: a category among the seven (rule
    /// ED1).
    pub place: Option<(usize, usize)>,
    /// The mark "Changed by you" is on it.
    pub changed: bool,
    pub fixed: bool,
    /// The control is greyed and does nothing; a line says why.
    pub disabled: bool,
}

impl Item {
    fn new(depth: u8, region: Region, kind: Kind, name: impl Into<String>) -> Item {
        let name = name.into();
        Item {
            depth,
            region,
            kind,
            label: name.clone(),
            name,
            description: Vec::new(),
            value: String::new(),
            stop: None,
            inside: None,
            act: Act::None,
            place: None,
            changed: false,
            fixed: false,
            disabled: false,
        }
    }

    fn with(mut self, edit: impl FnOnce(&mut Item)) -> Item {
        edit(&mut self);
        self
    }

    /// Whether the item can be reached with the keyboard.
    pub fn is_control(&self) -> bool {
        self.stop.is_some()
    }
}

/// The page as a list of items (sections 3.1 and 13).
pub fn describe(page: &Page) -> Vec<Item> {
    let mut items: Vec<Item> = Vec::new();
    items.push(Item::new(0, Region::Top, Kind::Document, words::TITLE));
    items.push(Item::new(1, Region::Top, Kind::Heading(1), words::TITLE));
    if page.facts.private {
        items.push(Item::new(1, Region::Top, Kind::Text, words::PRIVATE_LINE));
    }
    for notice in &page.facts.notices {
        items.push(Item::new(1, Region::Top, Kind::Text, notice.clone()));
    }
    if page.new_view {
        main_new_view(page, &mut items);
        return items;
    }
    items.push(
        Item::new(1, Region::Top, Kind::Search, words::SEARCH_LABEL).with(|item| {
            item.value = page.text.clone();
            item.stop = Some(Stop::Search);
            item.act = Act::Press(Stop::Search);
        }),
    );
    items.push(
        Item::new(1, Region::Top, Kind::Button, words::FILTER_LEAVES).with(|item| {
            item.stop = Some(Stop::Filter);
            item.description = vec![words::FILTER_SAYS.to_owned()];
            item.act = Act::Press(Stop::Filter);
            item.value = if page.leaves { words::ON } else { words::OFF }.to_owned();
        }),
    );
    // The list of categories.
    items.push(
        Item::new(1, Region::Side, Kind::Categories, words::CAT_LIST).with(|item| {
            item.stop = Some(Stop::Categories);
            item.act = Act::Press(Stop::Categories);
        }),
    );
    for (index, cat) in Cat::ALL.into_iter().enumerate() {
        items.push(
            Item::new(
                2,
                Region::Side,
                Kind::Category {
                    selected: cat == page.cat,
                },
                cat.name(),
            )
            .with(|item| {
                item.place = Some((index + 1, Cat::ALL.len()));
                item.act = Act::Category(cat);
                item.stop = Some(Stop::Categories);
            }),
        );
    }
    main(page, &mut items);
    items
}

/// At the end of General, the button that puts everything back (rule ER2); and after whatever
/// is shown, what was said of it and "Undo".
fn reset_items(page: &Page, items: &mut Vec<Item>) {
    if page.puts_all_back_here() {
        items.push(
            Item::new(1, Region::Main, Kind::Button, words::RESET_BUTTON).with(|item| {
                item.stop = Some(Stop::PutAllBack);
                item.act = Act::Press(Stop::PutAllBack);
            }),
        );
    }
    if let Some(line) = &page.reset_line {
        items.push(Item::new(1, Region::Main, Kind::Status, line.clone()));
    }
    if page.undo.is_some() {
        items.push(
            Item::new(1, Region::Main, Kind::Button, words::RESET_UNDO).with(|item| {
                item.stop = Some(Stop::Undo);
                item.act = Act::Press(Stop::Undo);
            }),
        );
    }
}

fn main_new_view(page: &Page, items: &mut Vec<Item>) {
    items.push(Item::new(
        1,
        Region::Main,
        Kind::Heading(2),
        words::NEW_HEADING,
    ));
    items.push(Item::new(1, Region::Main, Kind::Text, words::NEW_INTRO));
    for entry in page.shown() {
        thing_items(page, entry, items, 1);
    }
    items.push(
        Item::new(1, Region::Main, Kind::Button, words::NEW_DONE).with(|item| {
            item.stop = Some(Stop::Done);
            item.act = Act::Press(Stop::Done);
        }),
    );
}

fn question(page: &Page, items: &mut Vec<Item>) -> bool {
    let Some(question) = &page.question else {
        return false;
    };
    items.push(
        Item::new(1, Region::Main, Kind::Dialog, question.heading.clone()).with(|item| {
            item.description = question.lines.clone();
        }),
    );
    items.push(Item::new(
        2,
        Region::Main,
        Kind::Heading(2),
        question.heading.clone(),
    ));
    for line in &question.lines {
        items.push(Item::new(2, Region::Main, Kind::Text, line.clone()));
    }
    for (row, under) in &question.rows {
        items.push(Item::new(2, Region::Main, Kind::Text, row.clone()));
        if let Some(under) = under {
            items.push(Item::new(3, Region::Main, Kind::Text, under.clone()));
        }
    }
    if let Some(label) = question.box_label {
        items.push(
            Item::new(
                2,
                Region::Main,
                Kind::CheckBox {
                    ticked: question.ticked,
                },
                label,
            )
            .with(|item| {
                item.stop = Some(Stop::Box);
                item.act = Act::Press(Stop::Box);
            }),
        );
    }
    for note in &question.notes {
        items.push(Item::new(2, Region::Main, Kind::Text, note.clone()));
    }
    items.push(
        Item::new(2, Region::Main, Kind::Button, words::CANCEL).with(|item| {
            item.stop = Some(Stop::Cancel);
            item.act = Act::Press(Stop::Cancel);
        }),
    );
    items.push(
        Item::new(2, Region::Main, Kind::Button, question.yes.clone()).with(|item| {
            item.stop = Some(Stop::Yes);
            item.act = Act::Press(Stop::Yes);
        }),
    );
    true
}

fn main(page: &Page, items: &mut Vec<Item>) {
    if question(page, items) {
        return;
    }
    let typed = !page.text.trim().is_empty();
    let found = if typed { Some(page.found()) } else { None };
    if let Some(found) = &found {
        if let Some(line) = &found.line {
            items.push(Item::new(1, Region::Main, Kind::Status, line.clone()));
        }
        for sentence in &found.none {
            items.push(Item::new(1, Region::Main, Kind::Status, *sentence));
        }
    } else if page.leaves {
        items.push(Item::new(
            1,
            Region::Main,
            Kind::Heading(2),
            words::FILTER_HEADING,
        ));
    } else {
        items.push(
            Item::new(1, Region::Main, Kind::Heading(2), page.cat.name())
                .with(|item| item.description = vec![page.cat.says().to_owned()]),
        );
    }
    // What follows from the person's own act is said without moving the keyboard (rule ED5).
    // A line that stands under its own row (the two after a switch of the mode, rule EP3) is
    // said there, as a status, and is not said a second time at the top of the page (issue #472,
    // W9).
    let shown = page.shown();
    for line in &page.said {
        let under_its_row = page
            .after_act
            .iter()
            .any(|(id, other)| other == line && shown.iter().any(|entry| entry.id == *id));
        if !under_its_row &&
            !items
                .iter()
                .any(|item| item.kind == Kind::Status && item.name == *line)
        {
            items.push(Item::new(1, Region::Main, Kind::Status, line.clone()));
        }
    }
    let mut last_cat: Option<Cat> = None;
    let mut last_group: Option<&str> = None;
    for entry in shown {
        let listing = found.is_some() || page.leaves;
        if listing && last_cat != Some(entry.cat) {
            items.push(Item::new(
                1,
                Region::Main,
                Kind::Heading(2),
                entry.cat.name(),
            ));
            last_cat = Some(entry.cat);
            last_group = None;
        }
        if !entry.group.is_empty() && last_group != Some(entry.group) && entry.group != entry.name {
            items.push(Item::new(1, Region::Main, Kind::Heading(3), entry.group));
        }
        last_group = Some(entry.group);
        thing_items(page, entry, items, 1);
        // Rule EF5: a setting found by a line that is folded away is shown with that line open.
        if let Some(found) = &found &&
            super::search::found_in_folded_line(
                &page.context,
                &page.keymap,
                &page.profile,
                entry,
                &found.typed,
            )
        {
            for line in entry.folded {
                items.push(Item::new(
                    2,
                    Region::Main,
                    Kind::Text,
                    words::fill(
                        line,
                        &[("engine", &page.context.engine_name(&page.profile))],
                    ),
                ));
            }
        }
    }
    if let Some(found) = &found &&
        found.button
    {
        items.push(
            Item::new(1, Region::Main, Kind::Button, words::RESET_BUTTON).with(|item| {
                item.stop = Some(Stop::FoundButton);
                item.act = Act::Press(Stop::FoundButton);
            }),
        );
    }
    reset_items(page, items);
}

fn thing_items(page: &Page, entry: &'static Thing, items: &mut Vec<Item>, depth: u8) {
    let region = Region::Main;
    let engine = page.context.engine_name(&page.profile);
    let name = entry.name_with(&engine);
    let mut description: Vec<String> = Vec::new();
    if !entry.says.is_empty() && entry.id != "protection.mode" {
        description.push(entry.says_with(&engine));
    }
    let lines = page.lines_of(entry);
    let changed = entry.is_setting() && page.is_changed(entry);
    let fixed = page.is_fixed(entry.id);
    let stop = Stop::Thing(entry.id);
    match entry.control {
        Control::Line => {
            if entry.id == "the version" {
                // Rule EB1: the line states a fact and no control is drawn for it. It is a stop of
                // the keyboard all the same (rule EO2: every thing of the category is), so that
                // what is read there is not passed over.
                items.push(
                    Item::new(depth, region, Kind::Text, page.version_line()).with(|item| {
                        item.stop = Some(stop);
                    }),
                );
                // The lines under the version (rule EA2): what the file beside the program says
                // is not used.
                if page.text.trim().is_empty() && !page.leaves {
                    for line in &page.facts.file_lines {
                        items.push(Item::new(depth + 1, region, Kind::Text, line.clone()));
                    }
                }
                return;
            }
            items.push(
                Item::new(depth, region, Kind::Text, name)
                    .with(|item| item.description = description.clone()),
            );
            for line in lines {
                items.push(Item::new(depth + 1, region, Kind::Text, line));
            }
            if entry.id == "default browser" {
                items.push(
                    Item::new(depth + 1, region, Kind::Button, words::DEFAULT_BUTTON).with(
                        |item| {
                            item.stop = Some(stop);
                            item.act = Act::Press(stop);
                        },
                    ),
                );
            }
        },
        Control::Switch => {
            let on = page.value(entry.id) == "on";
            items.push(
                Item::new(depth, region, Kind::Switch { on }, name.clone()).with(|item| {
                    item.value = (if on { words::ON } else { words::OFF }).to_owned();
                    item.description = {
                        let mut all = description.clone();
                        if changed {
                            all.push(words::CHANGED_MARK.to_owned());
                        }
                        all.extend(lines.clone());
                        all
                    };
                    item.stop = Some(stop);
                    item.act = Act::Press(stop);
                    item.changed = changed;
                    item.fixed = fixed;
                }),
            );
            under(
                page,
                entry,
                &name,
                &description,
                &lines,
                changed,
                items,
                depth,
            );
        },
        Control::Choice if entry.id == "protection.mode" => {
            items.push(
                Item::new(depth, region, Kind::ModeGroup, words::MODE_GROUP).with(|item| {
                    item.value = page.profile.mode.name().to_owned();
                    item.stop = Some(stop);
                }),
            );
            for mode in Mode::ALL {
                let sentences: Vec<String> = match mode {
                    Mode::UserFriendly => vec![words::UF_1, words::UF_3],
                    Mode::PrivacyFirst => vec![words::PF_1, words::PF_3],
                }
                .into_iter()
                .map(str::to_owned)
                .collect();
                let mut text = vec![sentences.join(" ")];
                if mode == Mode::PrivacyFirst {
                    text.push(words::PF_WARNING.to_owned());
                }
                items.push(
                    Item::new(
                        depth + 1,
                        region,
                        Kind::Mode {
                            chosen: page.profile.mode == mode,
                            moved: page.focus == stop && page.on.as_deref() == Some(mode.id()),
                        },
                        mode.name(),
                    )
                    .with(|item| {
                        item.description = text;
                        item.stop = Some(stop);
                        item.act = Act::Choose("protection.mode", mode.id().to_owned());
                    }),
                );
            }
            for line in lines {
                items.push(Item::new(depth + 1, region, Kind::Status, line));
            }
        },
        Control::Choice if entry.id == "search.engine" => {
            engine_items(
                page,
                entry,
                &name,
                &description,
                &lines,
                changed,
                items,
                depth,
            );
        },
        Control::Choice if entry.id == "appearance.palette" => {
            if page.facts.contrast_theme {
                items.push(Item::new(
                    depth,
                    region,
                    Kind::Status,
                    words::CONTRAST_THEME,
                ));
            }
            let value = page.value(entry.id);
            items.push(
                Item::new(depth, region, Kind::ModeGroup, name.clone()).with(|item| {
                    item.value = page.context.words_of(entry, &value);
                    item.description = description.clone();
                    item.stop = Some(stop);
                    item.changed = changed;
                    item.fixed = fixed;
                }),
            );
            for (stored, shown) in page.context.values_of(entry) {
                let says = match stored.as_str() {
                    "fjord" => words::PALETTE_FJORD_SAYS,
                    "birch" => words::PALETTE_BIRCH_SAYS,
                    "aurora" => words::PALETTE_AURORA_SAYS,
                    _ => words::PALETTE_KAAMOS_SAYS,
                };
                items.push(
                    Item::new(
                        depth + 1,
                        region,
                        Kind::Mode {
                            chosen: stored == value,
                            moved: page.focus == stop &&
                                page.on.as_deref() == Some(stored.as_str()),
                        },
                        shown,
                    )
                    .with(|item| {
                        item.description = vec![says.to_owned()];
                        item.stop = Some(stop);
                        item.act = Act::Choose(entry.id, stored);
                    }),
                );
            }
            under(
                page,
                entry,
                &name,
                &description,
                &lines,
                changed,
                items,
                depth,
            );
        },
        Control::Choice => {
            let values = page.context.values_of(entry);
            if values.is_empty() {
                items.push(Item::new(depth, region, Kind::Text, name.clone()));
                items.push(Item::new(depth + 1, region, Kind::Text, words::ENGINE_NONE));
                for line in &description {
                    items.push(Item::new(depth + 1, region, Kind::Text, line.clone()));
                }
                return;
            }
            let value = page.value(entry.id);
            let open = page.open && page.focus == stop;
            let now = page.context.words_of(entry, &value);
            let short = drawn_value(entry.id, &value).unwrap_or(&now).to_owned();
            items.push(
                Item::new(depth, region, Kind::Choice { open }, name.clone()).with(|item| {
                    item.label = short;
                    item.value = now;
                    item.description = {
                        let mut all = description.clone();
                        if changed {
                            all.push(words::CHANGED_MARK.to_owned());
                        }
                        all.extend(lines.clone());
                        all
                    };
                    item.stop = Some(stop);
                    item.act = Act::Press(stop);
                    item.changed = changed;
                    item.fixed = fixed;
                    item.disabled = page.is_greyed(entry.id);
                }),
            );
            if open {
                for (stored, shown) in values {
                    items.push(
                        Item::new(
                            depth + 1,
                            region,
                            Kind::Option {
                                current: stored == value,
                                moved: page.on.as_deref() == Some(stored.as_str()),
                            },
                            shown,
                        )
                        .with(|item| {
                            item.stop = Some(stop);
                            item.act = Act::Choose(entry.id, stored);
                        }),
                    );
                }
            }
            under(
                page,
                entry,
                &name,
                &description,
                &lines,
                changed,
                items,
                depth,
            );
            if entry.id == proxy::SERVER {
                server_fields(page, items, depth);
            }
        },
        Control::DataFolder => {
            let kept = page.facts.data_folder.as_deref();
            let place = kept.unwrap_or(words::DATA_NOWHERE);
            items.push(
                Item::new(depth, region, Kind::Text, format!("{name}  {place}")).with(|item| {
                    item.description = description.clone();
                    // Without a button it is still a stop of the keyboard (rule EO2).
                    if kept.is_none() {
                        item.stop = Some(stop);
                    }
                }),
            );
            if kept.is_some() {
                items.push(
                    Item::new(depth + 1, region, Kind::Button, words::DATA_OPEN).with(|item| {
                        item.stop = Some(stop);
                        item.act = Act::Press(stop);
                    }),
                );
            }
            for line in &description {
                items.push(Item::new(depth + 1, region, Kind::Text, line.clone()));
            }
        },
        Control::Folder => {
            items.push(Item::new(
                depth,
                region,
                Kind::Text,
                format!("{name}  {}", page.facts.folder),
            ));
            items.push(
                Item::new(depth + 1, region, Kind::Button, words::DOWNLOADS_CHANGE).with(|item| {
                    item.stop = Some(stop);
                    item.act = Act::Press(stop);
                }),
            );
            under(
                page,
                entry,
                &name,
                &description,
                &lines,
                changed,
                items,
                depth,
            );
        },
        Control::Place => {
            let stored = page.value(entry.id);
            let state = page.context.words_of(entry, &stored);
            let editing = page.placing.as_ref();
            // The name and the place as it is kept, or the words that none is chosen.
            items.push(
                Item::new(depth, region, Kind::Text, format!("{name}  {state}")).with(|item| {
                    item.description = description.clone();
                    item.changed = changed;
                    item.fixed = fixed;
                }),
            );
            let button = if editing.is_some() {
                location_words::PLACE_USE
            } else if stored.is_empty() {
                location_words::NO_PLACE_BUTTON
            } else {
                location_words::PLACE_CHANGE
            };
            items.push(
                Item::new(depth + 1, region, Kind::Button, button).with(|item| {
                    item.stop = Some(stop);
                    item.act = Act::Press(stop);
                }),
            );
            if let Some(field) = editing {
                items.push(Item::new(
                    depth + 1,
                    region,
                    Kind::Text,
                    location_words::PLACE_FIELD,
                ));
                items.push(
                    Item::new(depth + 1, region, Kind::Field, location_words::PLACE_FIELD)
                        .with(|item| item.value = field.text.clone()),
                );
                if let Some(bad) = &field.bad {
                    items.push(Item::new(depth + 1, region, Kind::Status, bad.clone()));
                }
                // The towns that begin as the text does, each a button that picks it.
                for (at, shown) in field.matches.iter().enumerate() {
                    items.push(
                        Item::new(depth + 2, region, Kind::Button, shown.clone()).with(|item| {
                            item.stop = Some(stop);
                            item.act = Act::Town(at);
                        }),
                    );
                }
            }
            under(
                page,
                entry,
                &name,
                &description,
                &lines,
                changed,
                items,
                depth,
            );
        },
        Control::Button => {
            items.push(
                Item::new(depth, region, Kind::Button, name.clone()).with(|item| {
                    item.description = description.clone();
                    item.stop = Some(stop);
                    item.act = Act::Press(stop);
                }),
            );
            for line in &description {
                items.push(Item::new(depth + 1, region, Kind::Text, line.clone()));
            }
        },
        Control::List => list_items(page, entry, items, depth, &description, &lines),
        Control::Keys => keys_items(page, entry, items, depth, &description),
    }
}

/// The search engines: a group of which one is chosen, each with its level, what is said of it
/// and a link to its policy, and under them how a level is decided (issue #2666). The name, the
/// level and the sentence are one item, so that a screen reader reads them together.
#[allow(clippy::too_many_arguments)]
fn engine_items(
    page: &Page,
    entry: &'static Thing,
    name: &str,
    description: &[String],
    lines: &[String],
    changed: bool,
    items: &mut Vec<Item>,
    depth: u8,
) {
    let region = Region::Main;
    let stop = Stop::Thing(entry.id);
    let value = page.value(entry.id);
    items.push(
        Item::new(depth, region, Kind::ModeGroup, name).with(|item| {
            item.value = page.context.words_of(entry, &value);
            item.description = description.to_vec();
            item.description
                .push(search_engines::SHORT_SOURCE.to_owned());
            item.stop = Some(stop);
            item.changed = changed;
            item.fixed = page.is_fixed(entry.id);
        }),
    );
    for (stored, shown) in page.context.values_of(entry) {
        let engine = search_engines::find(&stored);
        let open = engine.is_some_and(|engine| page.details == Some(engine.id));
        let act = Act::Choose(entry.id, stored.clone());
        items.push(
            Item::new(
                depth + 1,
                region,
                Kind::Mode {
                    chosen: stored == value,
                    moved: page.focus == stop && page.on.as_deref() == Some(stored.as_str()),
                },
                shown,
            )
            .with(|item| {
                if let Some(engine) = engine {
                    item.description = vec![format!("{} {}", engine.level_line(), engine.short)];
                    if open {
                        item.description.extend(engine.details());
                    }
                }
                item.stop = Some(stop);
                item.act = act;
            }),
        );
        if let Some(engine) = engine {
            let details = Stop::Details(engine.id);
            let named = words::fill(words::DETAILS_NAME, &[("engine", engine.name)]);
            items.push(
                Item::new(depth + 1, region, Kind::Disclosure { open }, named).with(|item| {
                    item.label = words::DETAILS.to_owned();
                    item.stop = Some(details);
                    item.act = Act::Press(details);
                }),
            );
            if open {
                let link = Stop::Policy(engine.id);
                let named = words::fill(words::POLICY_NAME, &[("engine", engine.name)]);
                items.push(
                    Item::new(depth + 1, region, Kind::Button, named).with(|item| {
                        item.label = words::POLICY.to_owned();
                        item.stop = Some(link);
                        item.act = Act::Press(link);
                    }),
                );
            }
        }
    }
    under(page, entry, name, description, lines, changed, items, depth);
    items.push(Item::new(
        depth,
        region,
        Kind::Heading(3),
        search_engines::HOW_HEADING,
    ));
    for line in search_engines::QUESTIONS {
        items.push(Item::new(depth, region, Kind::Text, line));
    }
    for line in [search_engines::HOW_LEVELS, search_engines::HOW_SOURCE] {
        items.push(Item::new(depth, region, Kind::Text, line));
    }
}

/// The fields of the proxy server (rule EG6), each under its label, and the line that says why
/// nothing loads while one of the two is missing.
fn server_fields(page: &Page, items: &mut Vec<Item>, depth: u8) {
    let region = Region::Main;
    for (field, label) in [
        (ServerField::Host, words::SERVER_HOST),
        (ServerField::Port, words::SERVER_PORT),
        (ServerField::User, words::SERVER_USER),
    ] {
        items.push(Item::new(depth + 1, region, Kind::Text, label));
        items.push(
            Item::new(depth + 1, region, Kind::Field, label).with(|item| {
                item.value = page.server_text(field);
                item.stop = Some(Stop::Field(field));
                item.act = Act::Press(Stop::Field(field));
            }),
        );
    }
    if !proxy::Server::of(&page.profile).is_complete() {
        items.push(Item::new(
            depth + 1,
            region,
            Kind::Status,
            words::SERVER_INCOMPLETE,
        ));
    }
}

/// The shorter words that the closed list shows for a value, where the design has them
/// (`main-window.md`, section 7, "Words"). The entry of the open list and what a screen reader
/// is told keep the full phrase.
fn drawn_value(id: &str, stored: &str) -> Option<&'static str> {
    match (id, stored) {
        ("connections.https_only", "on") => Some(words::HTTPS_ONLY_DRAWN),
        _ => None,
    }
}

/// The lines under a switch or a list that opens, and the mark with its button (rule EE9).
#[allow(clippy::too_many_arguments)]
fn under(
    _page: &Page,
    entry: &'static Thing,
    name: &str,
    description: &[String],
    lines: &[String],
    changed: bool,
    items: &mut Vec<Item>,
    depth: u8,
) {
    let region = Region::Main;
    for line in description {
        items.push(Item::new(depth + 1, region, Kind::Text, line.clone()));
    }
    for line in lines {
        items.push(Item::new(depth + 1, region, Kind::Status, line.clone()));
    }
    if changed {
        items.push(Item::new(
            depth + 1,
            region,
            Kind::Text,
            words::CHANGED_MARK,
        ));
        items.push(
            Item::new(
                depth + 1,
                region,
                Kind::Button,
                words::fill(words::PUT_BACK_NAME, &[("name", name)]),
            )
            .with(|item| {
                item.label = words::PUT_BACK.to_owned();
                item.stop = Some(Stop::PutBack(entry.id));
                item.act = Act::Press(Stop::PutBack(entry.id));
            }),
        );
    }
}

fn list_items(
    page: &Page,
    entry: &'static Thing,
    items: &mut Vec<Item>,
    depth: u8,
    description: &[String],
    lines: &[String],
) {
    let region = Region::Main;
    let stop = Stop::Thing(entry.id);
    items.push(
        Item::new(depth, region, Kind::List, entry.name).with(|item| {
            item.stop = Some(stop);
            item.description = description.to_vec();
        }),
    );
    for line in description {
        items.push(Item::new(depth + 1, region, Kind::Text, line.clone()));
    }
    for line in lines {
        items.push(Item::new(depth + 1, region, Kind::Status, line.clone()));
    }
    let rows = page.rows_of(entry.id);
    let empty = match entry.id {
        "site_data.keep_for_sites" => words::KEEP_EMPTY,
        "blocking.off_for_sites" => words::OFFSITES_EMPTY,
        EXCEPTED => words::EXCEPTED_EMPTY,
        POPUPS => words::POPUPS_EMPTY,
        proxy::BYPASS => words::BYPASS_EMPTY,
        _ => words::ANSWERS_EMPTY,
    };
    if rows.is_empty() {
        items.push(Item::new(depth + 1, region, Kind::Text, empty));
    }
    let buttons = page.buttons_of(entry.id);
    for (index, row) in rows.iter().enumerate() {
        items.push(Item::new(depth + 1, region, Kind::Row, row.clone()));
        let button = ListButton::Remove(index);
        let at = buttons.iter().position(|candidate| *candidate == button);
        items.push(
            Item::new(
                depth + 2,
                region,
                Kind::Button,
                words::fill(words::REMOVE_NAME, &[("entry", row)]),
            )
            .with(|item| {
                item.label = words::BTN_REMOVE.to_owned();
                item.stop = Some(stop);
                item.inside = at;
                item.act = Act::InList(entry.id, button);
            }),
        );
    }
    // Only the list with "Add a site" has the field.
    if let Some(field) = &page.adding &&
        field.list == entry.id
    {
        items.push(
            Item::new(depth + 1, region, Kind::Field, words::ADD_FIELD).with(|item| {
                item.value = field.text.clone();
            }),
        );
        if let Some(bad) = &field.bad {
            items.push(Item::new(depth + 2, region, Kind::Status, bad.clone()));
        }
    }
    for (button, label) in [
        (ListButton::Add, words::ADD_SITE),
        (ListButton::RemoveAll, words::REMOVE_ALL),
    ] {
        if let Some(at) = buttons.iter().position(|candidate| *candidate == button) {
            items.push(
                Item::new(depth + 1, region, Kind::Button, label).with(|item| {
                    item.stop = Some(stop);
                    item.inside = Some(at);
                    item.act = Act::InList(entry.id, button);
                }),
            );
        }
    }
}

fn keys_items(
    page: &Page,
    entry: &'static Thing,
    items: &mut Vec<Item>,
    depth: u8,
    description: &[String],
) {
    let region = Region::Main;
    let stop = Stop::Thing(entry.id);
    items.push(
        Item::new(depth, region, Kind::List, entry.name).with(|item| {
            item.stop = Some(stop);
            item.description = description.to_vec();
        }),
    );
    for line in description {
        items.push(Item::new(depth + 1, region, Kind::Text, line.clone()));
    }
    let buttons = page.buttons_of(entry.id);
    let typed = super::search::words_of(&page.text);
    for (index, command) in page.keymap.commands.iter().enumerate() {
        let keys = page.keymap.keys_of(&page.profile, &command.name);
        // Rule EF5: while a search is on, the commands that match are shown.
        if !typed.is_empty() {
            let own = super::search::words_of(&format!("{} {}", command.label, keys.join(" ")));
            if !typed
                .iter()
                .all(|word| own.iter().any(|w| w.starts_with(word.as_str()))) &&
                page.keymap.commands.iter().any(|other| {
                    let other_keys = page.keymap.keys_of(&page.profile, &other.name);
                    let own = super::search::words_of(&format!(
                        "{} {}",
                        other.label,
                        other_keys.join(" ")
                    ));
                    typed
                        .iter()
                        .all(|word| own.iter().any(|w| w.starts_with(word.as_str())))
                })
            {
                continue;
            }
        }
        let shown_keys = if keys.is_empty() {
            words::KEY_NONE.to_owned()
        } else {
            keys.join(", ")
        };
        let changed = page.profile.keys.contains_key(&command.name);
        items.push(
            Item::new(
                depth + 1,
                region,
                Kind::Row,
                format!("{}: {}", command.label, shown_keys),
            )
            .with(|item| {
                item.changed = changed;
                item.label = command.label.clone();
                item.value = shown_keys.clone();
            }),
        );
        if command.fixed {
            items.push(Item::new(depth + 2, region, Kind::Text, words::KEY_FIXED));
            continue;
        }
        if let Some(waiting) = page.waiting.as_ref().filter(|w| w.command == index) &&
            let Some(line) = &waiting.line
        {
            items.push(Item::new(depth + 2, region, Kind::Status, line.clone()));
        }
        let at = |button: &ListButton| buttons.iter().position(|candidate| candidate == button);
        for (number, key) in keys.iter().enumerate() {
            for (button, label) in [
                (ListButton::KeyChange(index, number), words::KEY_CHANGE),
                (ListButton::KeyRemove(index, number), words::BTN_REMOVE),
            ] {
                let place = at(&button);
                items.push(
                    Item::new(
                        depth + 2,
                        region,
                        Kind::Button,
                        format!("{label} {key}: {}", command.label),
                    )
                    .with(|item| {
                        item.label = label.to_owned();
                        item.stop = Some(stop);
                        item.inside = place;
                        item.act = Act::InList(entry.id, button);
                    }),
                );
            }
        }
        let add = ListButton::KeyAdd(index);
        let place = at(&add);
        items.push(
            Item::new(
                depth + 2,
                region,
                Kind::Button,
                format!("{}: {}", words::KEY_ADD, command.label),
            )
            .with(|item| {
                item.label = words::KEY_ADD.to_owned();
                item.stop = Some(stop);
                item.inside = place;
                item.act = Act::InList(entry.id, add);
            }),
        );
        for (button, label) in [
            (ListButton::KeyUse(index), words::KEY_TAKE),
            (ListButton::KeyCancel(index), words::CANCEL),
            (ListButton::KeyPutBack(index), words::PUT_BACK),
        ] {
            if let Some(place) = at(&button) {
                items.push(
                    Item::new(
                        depth + 2,
                        region,
                        Kind::Button,
                        format!("{label}: {}", command.label),
                    )
                    .with(|item| {
                        item.label = label.to_owned();
                        item.stop = Some(stop);
                        item.inside = Some(place);
                        item.act = Act::InList(entry.id, button);
                    }),
                );
            }
        }
        if changed {
            items.push(Item::new(
                depth + 2,
                region,
                Kind::Text,
                words::CHANGED_MARK,
            ));
        }
    }
}

/// The items of the row for the place, as places in the list: the line with its name, the button,
/// the form and the towns that open under it, and the lines under them. They are the item with
/// the name and all that follows it and stands deeper, so that the next row is not in it (issue
/// #472, W6: the window brings the whole of them into view when the label "No place chosen"
/// opens the page, and when the list of towns appears). `None` when the page shows no such row.
pub fn place_group(items: &[Item]) -> Option<(usize, usize)> {
    let button = items.iter().position(|item| {
        item.kind == Kind::Button && item.stop == Some(Stop::Thing(super::place::ID))
    })?;
    let first = button.checked_sub(1)?;
    let depth = items[first].depth;
    let last = items[first + 1..]
        .iter()
        .position(|item| item.depth <= depth)
        .map_or(items.len() - 1, |ahead| first + ahead);
    Some((first, last))
}

/// Whether this item of the list is where the keyboard is now.
pub fn has_keyboard(page: &Page, item: &Item) -> bool {
    let Some(stop) = item.stop else {
        return false;
    };
    if page.focus != stop {
        return false;
    }
    // A town that the field of the place found has the keyboard when the arrow keys are on it,
    // and the button of the place does not while they are.
    if let Act::Town(at) = item.act {
        return page
            .placing
            .as_ref()
            .is_some_and(|field| field.chosen == Some(at));
    }
    if item.kind == Kind::Button &&
        item.inside.is_none() &&
        page.placing
            .as_ref()
            .is_some_and(|field| field.chosen.is_some())
    {
        return false;
    }
    match item.inside {
        Some(at) => page.inside == at,
        None => {
            !matches!(
                item.kind,
                Kind::Option { .. } | Kind::Mode { .. } | Kind::Category { .. }
            ) || match item.kind {
                Kind::Option { moved, .. } | Kind::Mode { moved, .. } => moved,
                Kind::Category { selected } => selected,
                _ => true,
            }
        },
    }
}

/// The item on the screen that has the keyboard, to be brought into view. The list of
/// categories has the keyboard with the chosen category but is not drawn itself, so it is the
/// category's row.
pub fn drawn_keyboard(page: &Page, items: &[Item]) -> Option<usize> {
    items
        .iter()
        .position(|item| item.kind != Kind::Categories && has_keyboard(page, item))
}

/// The engine of the list, or a button of its row, that has the keyboard: the items to bring
/// into view, from the first to the last. The rows are much taller than the lines under them, so
/// the page measures these to show them (issue #2666).
pub fn engine_keyboard(items: &[Item], page: &Page) -> Option<(usize, usize)> {
    let at = items.iter().position(|item| match item.kind {
        Kind::Mode { moved, .. } => moved && matches!(item.act, Act::Choose("search.engine", _)),
        _ => {
            matches!(item.stop, Some(Stop::Details(_) | Stop::Policy(_))) &&
                has_keyboard(page, item)
        },
    })?;
    // The head of the row, and its policy button where the details are open.
    let head = items[..=at]
        .iter()
        .rposition(|item| matches!(item.kind, Kind::Mode { .. }))?;
    let last = match items.get(head + 2).and_then(|item| item.stop) {
        Some(Stop::Policy(_)) if at != head => head + 2,
        _ => at,
    };
    Some((if at == head { at } else { head }, last))
}

/// The engine in use, where the keyboard is on the list of categories and Search is shown: the
/// item to bring into view when the category opens (issue #2689).
pub fn engine_in_use(items: &[Item], page: &Page) -> Option<usize> {
    if page.focus != Stop::Categories {
        return None;
    }
    items.iter().position(|item| {
        matches!(item.kind, Kind::Mode { chosen: true, .. }) &&
            matches!(item.act, Act::Choose("search.engine", _))
    })
}

/// The names of the controls of the page, which the check of the Windows tree reads: the settings
/// of the build in the category that is shown. Used by the self-check.
pub fn control_names(items: &[Item]) -> Vec<String> {
    items
        .iter()
        .filter(|item| item.is_control())
        .map(|item| item.name.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::keys::Keymap;
    use crate::settings::page::{Facts, Key, OpenAt};
    use crate::settings::profile::{Context, Profile};

    fn page(profile: Profile, at: OpenAt) -> Page {
        Page::open(
            Context::model(),
            Keymap::model(),
            profile,
            Facts::default(),
            at,
        )
    }

    fn names(items: &[Item]) -> Vec<String> {
        items.iter().map(|item| item.name.clone()).collect()
    }

    /// The Search category with the list of engines of the window.
    fn engines(profile: Profile) -> Page {
        let mut page = Page::open(
            crate::settings::window::context(),
            Keymap::model(),
            profile,
            Facts::default(),
            OpenAt::Menu,
        );
        page.show_category(Cat::Search);
        page
    }

    fn usual() -> Profile {
        Profile::new(&crate::settings::window::context())
    }

    /// The rows of the engines: the items of each, from its head to the next row.
    fn rows(items: &[Item]) -> Vec<&[Item]> {
        crate::settings::cards::blocks(items)
            .into_iter()
            .filter_map(|block| match block {
                crate::settings::cards::Block::Card(rows) => Some(rows),
                crate::settings::cards::Block::Alone(_) => None,
            })
            .flatten()
            .filter(|row| matches!(items[row.start].kind, Kind::Mode { .. }))
            .map(|row| &items[row])
            .collect()
    }

    /// Issues #2666 and #2689: a closed row is read as the name, the level and the short
    /// sentence, with "Details" in it, and the three questions are on the page.
    #[test]
    fn each_engine_is_read_with_its_level_and_short_sentence_and_has_details() {
        let items = describe(&engines(usual()));
        let rows = rows(&items);
        assert_eq!(rows.len(), search_engines::ENGINES.len());
        for (row, engine) in rows.iter().zip(&search_engines::ENGINES) {
            assert_eq!(row.len(), 2, "closed: {}", engine.name);
            assert_eq!(row[0].name, engine.name);
            assert_eq!(
                row[0].description,
                [format!(
                    "Privacy: {}. {}",
                    engine.level().word(),
                    engine.short
                )]
            );
            assert_eq!(
                matches!(row[0].kind, Kind::Mode { chosen: true, .. }),
                engine.id == "brave"
            );
            assert_eq!(row[1].kind, Kind::Disclosure { open: false });
            assert_eq!(row[1].name, format!("Details of {}", engine.name));
            assert_eq!(row[1].stop, Some(Stop::Details(engine.id)));
            assert!(crate::settings::cards::taps(row).is_none());
        }
        let group = items
            .iter()
            .find(|item| item.kind == Kind::ModeGroup)
            .expect("the list");
        assert_eq!(
            group.description.last().map(String::as_str),
            Some(search_engines::SHORT_SOURCE)
        );
        let said = names(&items);
        assert!(said.iter().any(|name| name == "How we decide"));
        for question in search_engines::QUESTIONS {
            assert!(said.iter().any(|name| name == question), "{question}");
        }
    }

    #[test]
    fn details_open_one_engine_at_a_time_and_are_read_only_then() {
        let mut page = engines(usual());
        page.click(Stop::Details("brave"));
        page.click(Stop::Details("mojeek"));
        let items = describe(&page);
        for (row, engine) in rows(&items).iter().zip(&search_engines::ENGINES) {
            let open = engine.id == "mojeek";
            assert_eq!(row[1].kind, Kind::Disclosure { open }, "{}", engine.name);
            assert_eq!(row.len(), if open { 3 } else { 2 });
            assert_eq!(
                row[0].description[1..],
                if open { engine.details() } else { Vec::new() }
            );
            if open {
                assert_eq!(row[2].name, format!("Privacy policy of {}", engine.name));
                assert_eq!(row[2].stop, Some(Stop::Policy(engine.id)));
                assert!(
                    row[0]
                        .description
                        .iter()
                        .any(|line| line ==
                            "Company: United Kingdom. Policy read on 1 January 2027.")
                );
            }
        }
        assert_eq!(page.value("search.engine"), "brave", "nothing is chosen");
        page.click(Stop::Details("mojeek"));
        assert_eq!(page.details, None);
        // A closed row has no button to the policy.
        page.click(Stop::Policy("mojeek"));
        assert_eq!(page.policy, None);
    }

    #[test]
    fn an_engine_is_chosen_by_keyboard_and_the_rows_follow_the_list_in_the_tab_order() {
        let mut page = engines(usual());
        page.focus_stop(Stop::Thing("search.engine"));
        // Brave Search is the fourth; the next is Ecosia.
        page.press(Key::Down);
        assert_eq!(
            page.value("search.engine"),
            "brave",
            "looking chooses nothing"
        );
        page.press(Key::Space);
        assert_eq!(page.value("search.engine"), "ecosia");
        page.press(Key::Down);
        page.press(Key::Down);
        page.press(Key::Enter);
        assert_eq!(page.value("search.engine"), "yahoo");
        let stops = page.stops();
        let at = stops
            .iter()
            .position(|stop| *stop == Stop::Thing("search.engine"))
            .expect("the list");
        for (number, engine) in search_engines::ENGINES.iter().enumerate() {
            assert_eq!(stops[at + 1 + number], Stop::Details(engine.id));
        }
        page.press(Key::Tab);
        assert_eq!(page.focus, Stop::Details("duckduckgo"));
        page.press(Key::Enter);
        assert_eq!(page.details, Some("duckduckgo"));
        page.press(Key::Tab);
        assert_eq!(page.focus, Stop::Policy("duckduckgo"));
        page.press(Key::Enter);
        assert_eq!(
            page.policy,
            Some(search_engines::engine("duckduckgo").policy)
        );
        page.press(Key::Tab);
        assert_eq!(page.focus, Stop::Details("mojeek"));
    }

    /// The row that is brought into view is the one that the keyboard is on, whole, not the
    /// head of the list.
    #[test]
    fn the_engine_with_the_keyboard_is_the_one_brought_into_view() {
        let mut page = engines(usual());
        let shown = |page: &Page| {
            let items = describe(page);
            engine_keyboard(&items, page)
                .map(|(first, last)| (items[first].name.clone(), items[last].name.clone()))
        };
        let both = |first: &str, last: &str| Some((first.to_owned(), last.to_owned()));
        assert_eq!(shown(&page), None);
        page.focus_stop(Stop::Thing("search.engine"));
        assert_eq!(shown(&page), both("Brave Search", "Brave Search"));
        page.press(Key::Down);
        assert_eq!(shown(&page), both("Ecosia", "Ecosia"));
        page.click(Stop::Details("yahoo"));
        assert_eq!(shown(&page), both("Yahoo", "Privacy policy of Yahoo"));
        page.focus_stop(Stop::Policy("yahoo"));
        assert_eq!(shown(&page), both("Yahoo", "Privacy policy of Yahoo"));
        page.click(Stop::Details("yahoo"));
        assert_eq!(shown(&page), both("Yahoo", "Details of Yahoo"));
    }

    #[test]
    fn the_engine_in_use_is_brought_into_view_when_search_opens() {
        let mut page = engines(usual());
        let items = describe(&page);
        let at = engine_in_use(&items, &page).expect("the category has just opened");
        assert_eq!(items[at].name, "Brave Search");
        page.focus_stop(Stop::Thing("search.engine"));
        assert_eq!(engine_in_use(&describe(&page), &page), None);
    }

    #[test]
    fn the_page_is_a_document_named_settings_with_its_search_field_and_seven_categories() {
        let items = describe(&page(Profile::new(&Context::model()), OpenAt::Menu));
        assert_eq!(items[0].kind, Kind::Document);
        assert_eq!(items[0].name, "Settings");
        assert!(
            items
                .iter()
                .any(|item| item.kind == Kind::Search && item.name == "Search settings")
        );
        let categories: Vec<&str> = items
            .iter()
            .filter(|item| matches!(item.kind, Kind::Category { .. }))
            .map(|item| item.name.as_str())
            .collect();
        assert_eq!(
            categories,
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
        let list = items
            .iter()
            .find(|item| item.kind == Kind::Categories)
            .expect("a list");
        assert_eq!(list.name, "Categories");
    }

    #[test]
    fn with_the_keyboard_on_the_categories_the_chosen_row_is_brought_into_view() {
        let mut p = page(Profile::new(&Context::model()), OpenAt::Menu);
        p.focus_stop(Stop::Categories);
        p.show_category(Cat::About);
        let items = describe(&p);
        let at = drawn_keyboard(&p, &items).expect("a row");
        assert!(matches!(items[at].kind, Kind::Category { selected: true }));
        assert_eq!(items[at].name, "About");
    }

    #[test]
    fn a_switch_has_a_label_that_never_names_its_state_and_a_state_of_its_own() {
        let mut p = page(Profile::new(&Context::model()), OpenAt::OpenSettings);
        for on in [false, true] {
            p.profile.own.clear();
            if on {
                p.profile
                    .own
                    .insert("blocking.enabled".to_owned(), "off".to_owned());
            }
            let items = describe(&p);
            let switch = items
                .iter()
                .find(|item| item.name == "Block ads and trackers")
                .expect("the switch");
            // Rule EE7: the label is the same in both states; the state is in the switch.
            assert!(matches!(switch.kind, Kind::Switch { on: state } if state == !on));
            assert_eq!(switch.value, if on { "Off" } else { "On" });
        }
    }

    #[test]
    fn a_setting_that_differs_carries_the_mark_and_a_button_named_for_it() {
        let mut p = page(Profile::new(&Context::model()), OpenAt::Menu);
        p.profile
            .own
            .insert("appearance.theme".to_owned(), "dark".to_owned());
        p.show_category(Cat::Appearance);
        let items = describe(&p);
        let names = names(&items);
        assert!(names.iter().any(|name| name == "Changed by you"));
        assert!(names.iter().any(|name| name == "Put back: Colours"));
        let colours = items
            .iter()
            .find(|item| item.name == "Colours")
            .expect("colours");
        assert!(colours.changed);
        assert_eq!(colours.value, "Dark");
        assert!(
            colours
                .description
                .iter()
                .any(|line| line == "Changed by you")
        );
    }

    #[test]
    fn the_downloads_folder_says_its_sentence_and_that_it_is_fixed_and_is_not_in_this_window() {
        let folder = |context: Context, fixed: bool| {
            let mut profile = Profile::new(&context);
            let map = if fixed {
                &mut profile.fixed
            } else {
                &mut profile.own
            };
            map.insert("downloads.folder".to_owned(), "kept elsewhere".to_owned());
            let p = Page::open(
                context,
                Keymap::model(),
                profile,
                Facts::default(),
                OpenAt::Menu,
            );
            (describe(&p), p.stops())
        };
        let put_back = Stop::PutBack("downloads.folder");
        let sentence = "Files you download are saved in this folder.";

        let (items, stops) = folder(Context::model(), true);
        let said = names(&items);
        assert!(said.iter().any(|name| name == sentence));
        assert!(said.iter().any(|name| name == words::FIXED_LINE));
        assert!(!said.iter().any(|name| name == words::CHANGED_MARK));
        assert!(!stops.contains(&put_back));

        // This browser's window does not show the setting (rule EE10): neither button nor stop.
        let (items, stops) = folder(crate::settings::window::context(), false);
        assert!(!names(&items).iter().any(|name| name == sentence));
        assert!(items.iter().all(|item| item.stop != Some(put_back)));
        assert!(!stops.contains(&put_back));
    }

    #[test]
    fn every_category_has_its_sentence_under_its_title() {
        let mut p = page(Profile::new(&Context::model()), OpenAt::Menu);
        let mut said: Vec<String> = Vec::new();
        for cat in Cat::ALL {
            p.show_category(cat);
            let items = describe(&p);
            let title = items
                .iter()
                .find(|item| item.kind == Kind::Heading(2))
                .expect("the title");
            assert_eq!(title.name, cat.name());
            assert_eq!(title.description, [cat.says()], "{cat:?}");
            said.extend(title.description.clone());
        }
        said.sort();
        said.dedup();
        assert_eq!(said.len(), Cat::ALL.len(), "no two categories say the same");
        p.show_category(Cat::Privacy);
        assert!(
            describe(&p)
                .iter()
                .any(|item| item.description == [words::PRIVACY_PAGE_SAYS])
        );
    }

    #[test]
    fn a_remove_button_is_named_for_its_row() {
        let mut profile = Profile::new(&Context::model());
        profile.lists.off_sites = vec!["example.net".to_owned()];
        let p = page(profile, OpenAt::OpenSettings);
        let items = describe(&p);
        let remove = items
            .iter()
            .find(|item| item.name == "Remove example.net")
            .expect("the button");
        assert_eq!(remove.label, "Remove");
        assert!(items.iter().any(|item| item.name == "Remove all"));
    }

    #[test]
    fn a_question_is_a_dialog_named_by_its_heading_and_holds_the_page() {
        let mut p = page(
            Profile::new(&Context::model()).with_own(&[("appearance.theme", "dark")]),
            OpenAt::Menu,
        );
        p.click(Stop::PutAllBack);
        let items = describe(&p);
        let dialog = items
            .iter()
            .find(|item| item.kind == Kind::Dialog)
            .expect("a dialog");
        assert_eq!(dialog.name, "Put all settings back?");
        let stops: Vec<Stop> = items.iter().filter_map(|item| item.stop).collect();
        assert!(stops.contains(&Stop::Cancel) && stops.contains(&Stop::Yes));
        // The question stands in the place of what it asks about.
        assert!(!items.iter().any(|item| item.name == "Colours"));
    }

    #[test]
    fn what_a_search_finds_is_shown_where_it_stands_with_its_category_and_group() {
        let mut p = page(Profile::new(&Context::model()), OpenAt::Menu);
        p.type_search("dark");
        let items = describe(&p);
        let names = names(&items);
        assert!(names.contains(&"1 setting matches \"dark\".".to_owned()));
        assert!(names.contains(&"Appearance".to_owned()));
        assert!(names.contains(&"Colours".to_owned()));
        // The keyboard stops are those of rule EO2, for the results.
        let stops = p.stops();
        assert_eq!(stops.last(), Some(&Stop::Thing("appearance.theme")));
    }

    #[test]
    fn every_stop_of_the_page_is_an_item_of_the_description() {
        for at in [OpenAt::Menu, OpenAt::ChangeMode, OpenAt::OpenSettings] {
            let mut p = page(
                Profile::new(&Context::model()).with_own(&[("appearance.theme", "dark")]),
                at,
            );
            for cat in Cat::ALL {
                p.show_category(cat);
                let items = describe(&p);
                for stop in p.stops() {
                    assert!(
                        items.iter().any(|item| item.stop == Some(stop)),
                        "{stop:?} of {cat:?} is not drawn"
                    );
                }
            }
        }
    }

    /// Issue #472, W9: after a switch of the mode the page said its two lines twice, once at the
    /// top and once under the row of the mode. Each is said once, under the row.
    #[test]
    fn the_two_lines_after_a_switch_of_the_mode_are_said_once() {
        use crate::settings::page::Key;
        let mut p = page(
            Profile::new(&Context::model()).in_mode(Mode::PrivacyFirst),
            OpenAt::ChangeMode,
        );
        p.press(Key::Up);
        p.press(Key::Space);
        assert!(p.said.iter().any(|line| line == words::MODE_UF_ON));
        let items = describe(&p);
        for line in [words::MODE_UF_ON, words::MODE_PAGES] {
            let places: Vec<&Item> = items.iter().filter(|item| item.name == line).collect();
            assert_eq!(places.len(), 1, "{line:?} is said {} times", places.len());
            assert_eq!(places[0].kind, Kind::Status);
            assert!(places[0].depth > 1, "it stands under the row of the mode");
        }
    }
}
