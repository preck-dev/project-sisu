// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The panel that the site button opens, as data (section 5 of `docs/design/ux/site-button.md`,
//! rules SP1 to SP11, SA4, SA5, SA8 and SA9).
//!
//! [`Panel::new`] turns what is known about the page (its address, the kind of connection,
//! whether blocking is on, how many requests were blocked, what was blocked) into the panel's
//! contents: the heading, and the sections in their fixed order, each with its rows. The window
//! draws these rows, and the accessibility tree is made from the same rows, so that what is
//! drawn and what is said cannot differ. Nothing here knows about Iced.
//!
//! What this build leaves out, because the thing it would lead to does not exist yet (rule SK5:
//! a control that cannot be used is left out, not greyed): the line that names the protection
//! mode and its button (#129), the permissions a site may have been given (#76), step 2 of "Site
//! not working?" (#77) and "Open settings" (#79).

use crate::counter::{BlockedList, kind_word};
use crate::permission::location::{System, Trouble};
use crate::permission::{Kind, RowFacts};
use crate::site::{Connection, Site};
use crate::site_button::{Blocking, Waiting, count_row};
use crate::strings;
use crate::strings::permission as permission_words;

/// A control of the panel, as the keyboard goes through them and as a press names them.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Control {
    /// The switch that turns blocking off or on for this site.
    Switch,
    /// "Show": opens the list of what was blocked.
    Show,
    /// "Reload", beside the line about a page loaded under the other setting.
    Reload,
    /// Step 1 of "Site not working?".
    StepOne,
    /// Step 2 of "Site not working?": opens the report page.
    StepTwo,
    /// "Back", from the list to the panel.
    Back,
    /// "Copy list".
    CopyList,
    /// "Update list": more was blocked since the list was opened.
    UpdateList,
    /// The row of the site with this number in the list: opens and closes its addresses.
    Site(usize),
    /// "Remove" in the row of a kind that has an answer (rule PL3 of
    /// `docs/design/ux/permission-prompts.md`): the answer is forgotten for this host.
    Remove(Kind),
    /// "Show the question" in the row of a kind that was asked and not answered, or whose
    /// allowance was taken back (rule PL4).
    Ask(Kind),
    /// "Choose a place", under the row of the location when no place is chosen (rule LQ3 of
    /// `docs/design/location.md`): opens Settings at the place.
    ChoosePlace,
    /// "Open Windows settings", under the line that says that Windows does not let this program
    /// use the location (rule LS4 of `docs/design/location.md`): opens Windows' settings at the
    /// page of the location.
    OpenSystemSettings,
    /// "Allow on this site" and, once allowed, "Refuse again": the exception for the sites
    /// embedded in this one (`docs/design/third-party.md`).
    Embedded,
    /// "Allow new tabs on this site" and, once allowed, "Block new tabs on this site"
    /// (rule NT6 of `docs/design/ux/new-tabs.md`).
    NewTabs,
    /// "Settings for all sites", the last line of the panel (rule SD8): opens Settings at
    /// "Privacy and protection".
    Settings,
    /// "Clear this site's cookies and data" (rule SD1): asks first.
    ClearData,
    /// "Cancel" in that question (rule SD3).
    ClearCancel,
    /// "Clear" in that question.
    ClearConfirm,
}

impl Control {
    /// The name of the control's container in the window, which the survey finds its place by.
    pub fn id(self) -> String {
        match self {
            Control::Switch => "panel-switch".to_owned(),
            Control::Show => "panel-show".to_owned(),
            Control::Reload => "panel-reload".to_owned(),
            Control::StepOne => "panel-step-one".to_owned(),
            Control::StepTwo => "panel-step-two".to_owned(),
            Control::Back => "panel-back".to_owned(),
            Control::CopyList => "panel-copy-list".to_owned(),
            Control::UpdateList => "panel-update-list".to_owned(),
            Control::Site(index) => format!("panel-site-{index}"),
            Control::Remove(kind) => format!("panel-remove-{}", kind.id()),
            Control::Ask(kind) => format!("panel-ask-{}", kind.id()),
            Control::ChoosePlace => "panel-choose-place".to_owned(),
            Control::OpenSystemSettings => "panel-open-system-settings".to_owned(),
            Control::Embedded => "panel-embedded".to_owned(),
            Control::NewTabs => "panel-new-tabs".to_owned(),
            Control::Settings => "panel-settings".to_owned(),
            Control::ClearData => "panel-clear-data".to_owned(),
            Control::ClearCancel => "panel-clear-cancel".to_owned(),
            Control::ClearConfirm => "panel-clear-confirm".to_owned(),
        }
    }
}

/// What is known of the sites embedded in the page, while their cookies are refused.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Embedded {
    /// The page sent for something of another site, which was refused its cookies.
    pub refused: bool,
    /// The person made an exception for this site.
    pub excepted: bool,
    /// The window is private: it keeps no exception, and offers none to make or take back.
    pub private: bool,
}

/// Which of the panel's views is shown (rules SL1 and SD3).
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum View {
    #[default]
    Main,
    /// The list of what was blocked, inside the same panel.
    List,
    /// The question before the site's cookies and data are cleared.
    Clear,
}

/// One row of a section.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Row {
    /// A sentence. It is read with the section, and the sentences that a control depends on are
    /// also that control's description (rule SA5).
    Text(String),
    /// The words that head a section, where the section's name is also drawn.
    Title(String),
    /// The switch: its label never changes, and its state is the word "On" or "Off" (rule SP5).
    Switch {
        label: &'static str,
        on: bool,
        /// "Changing this reloads the page.", and the sentence for private windows (rule SA5).
        description: String,
    },
    /// A button, with the sentence that is drawn beside it, if there is one.
    Button {
        control: Control,
        beside: Option<String>,
        /// The words drawn on the button.
        label: String,
        /// The name an assistive tool is given. It begins with the word that is drawn (rule
        /// SA5), so that a person who speaks to the computer can say what they see.
        name: String,
        /// What the sentence beside it says, so that it is not lost to the keyboard (rule SA5).
        description: Option<String>,
        /// Whether what the button opens is open, if it opens something (rule SA9).
        expanded: Option<bool>,
    },
    /// An address of the list, with what it was for (rule SA9): the words drawn, and the same
    /// words as the item's name.
    Address {
        kind: &'static str,
        address: String,
        times: Option<String>,
    },
}

/// A section of the panel: a group with a name (rule SA4).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Section {
    pub name: String,
    pub description: Option<String>,
    pub rows: Vec<Row>,
}

/// The panel.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Panel {
    pub view: View,
    /// The words that head the panel: the site name, or one of the four for a page that is not
    /// from a site (section 5.3).
    pub heading: String,
    /// Under the heading, each on a line of its own (section 5.3).
    pub under_heading: Vec<String>,
    /// What the panel's description says (rule SA4).
    pub description: String,
    pub sections: Vec<Section>,
}

/// What is known about the page, for the panel.
#[derive(Clone, Debug)]
pub struct Facts<'a> {
    pub address: &'a str,
    pub connection: Connection,
    /// `None` for a page that is not from a site.
    pub blocking: Option<Blocking>,
    /// How many requests were blocked on this page.
    pub count: u32,
    /// The page was loaded under the other setting (rules SW4, SW5).
    pub waiting: Option<Waiting>,
    pub view: View,
    /// The list, as it was when it was opened, for the list view.
    pub list: Option<&'a BlockedList>,
    /// Which sites of the list are open.
    pub open: &'a [usize],
}

impl Panel {
    pub fn new(facts: &Facts<'_>) -> Panel {
        let site = Site::of(facts.address);
        let host = site
            .as_ref()
            .map_or_else(|| facts.address.to_owned(), |site| site.host.clone());
        let (first, second) = facts.connection.lines(&host);
        let heading = match (&site, facts.connection.plain_heading()) {
            (Some(site), _) if facts.connection.is_from_a_site() => site.name.clone(),
            (_, Some(heading)) => heading.to_owned(),
            (Some(site), None) => site.name.clone(),
            (None, None) => strings::HEADING_NO_SITE.to_owned(),
        };
        let mut under_heading = Vec::new();
        if let Some(site) = &site &&
            facts.connection.is_from_a_site() &&
            site.has_longer_host()
        {
            under_heading.push(strings::you_are_on(&site.host));
        }

        let blocking = facts.blocking.filter(|_| facts.connection.is_from_a_site());
        let description = match blocking {
            Some(blocking) => format!("{first} {}", blocking.sentence(facts.count)),
            None => first.clone(),
        };

        if facts.view == View::List &&
            let (Some(list), Some(_)) = (facts.list, blocking)
        {
            return Panel::list_view(facts, heading, under_heading, list);
        }
        if facts.view == View::Clear &&
            let (Some(site), Some(_)) = (&site, blocking)
        {
            return Panel::clear_view(&site.name);
        }

        let mut sections = vec![Section {
            name: strings::SECTION_CONNECTION.to_owned(),
            description: Some(format!("{first} {second}")),
            rows: vec![Row::Text(first), Row::Text(second)],
        }];
        if let Some(blocking) = blocking {
            sections.push(Panel::blocking_section(facts, blocking));
            sections.push(Section {
                name: strings::SECTION_MAY_DO.to_owned(),
                description: None,
                rows: vec![
                    Row::Title(strings::SECTION_MAY_DO.to_owned()),
                    Row::Text(strings::MAY_DO_NOTHING.to_owned()),
                ],
            });
            sections.push(Panel::not_working_section(blocking));
            sections.push(Panel::site_data_section());
            sections.push(Panel::settings_section());
        }
        Panel {
            view: View::Main,
            heading,
            under_heading,
            description,
            sections,
        }
    }

    /// The same panel with the rows of section 8 of `docs/design/ux/permission-prompts.md` in
    /// its section "What this site may do": one for each kind that has something to say, in the
    /// fixed order of the rows, each with what it is about, its state in words and one button
    /// (rules PL1 to PL4). With none, the section keeps the line that says that the site has to ask
    /// first. A panel that has no such section (a page that is not from a site) is left as it is.
    ///
    /// With `no_place`, the row of the location, if the site is allowed to know it, has a line
    /// under it: "No place chosen", and the button "Choose a place", which opens Settings at the
    /// place (rules LQ3 and PL2).
    pub fn with_permissions(mut self, rows: &[RowFacts], weeks: u32, no_place: bool) -> Panel {
        if self.view != View::Main {
            return self;
        }
        let Some(section) = self
            .sections
            .iter_mut()
            .find(|section| section.name == strings::SECTION_MAY_DO)
        else {
            return self;
        };
        if rows.is_empty() {
            return self;
        }
        section.rows = vec![Row::Title(strings::SECTION_MAY_DO.to_owned())];
        for row in rows {
            let (what, state) = row.texts(weeks);
            let line = format!("{what}: {state}");
            let control = match row.state {
                crate::permission::RowState::InUse | crate::permission::RowState::Remembered(_) => {
                    Control::Remove(row.kind)
                },
                crate::permission::RowState::Asked | crate::permission::RowState::TakenBack => {
                    Control::Ask(row.kind)
                },
            };
            section.rows.push(Row::Button {
                control,
                beside: Some(line.clone()),
                label: row.button().to_owned(),
                name: permission_words::button_name(row.button(), &what),
                description: Some(line),
                expanded: None,
            });
            let allowed = matches!(
                row.state,
                crate::permission::RowState::InUse |
                    crate::permission::RowState::Remembered(
                        crate::permission::Remembered::Always | crate::permission::Remembered::Once
                    )
            );
            if no_place && row.kind == Kind::Location && allowed {
                let line = crate::strings::location::NO_PLACE_LABEL.to_owned();
                section.rows.push(Row::Button {
                    control: Control::ChoosePlace,
                    beside: Some(line.clone()),
                    label: crate::strings::location::NO_PLACE_BUTTON.to_owned(),
                    name: crate::strings::location::NO_PLACE_BUTTON.to_owned(),
                    description: Some(line),
                    expanded: None,
                });
            }
        }
        self
    }

    /// The same panel, when the person chose the system's location service and it gave the page
    /// no position (rule LS4 of `docs/design/location.md`): under the row of the location, if
    /// the site is allowed to know it (the row has the button "Remove"), a line says why, in the
    /// words of the system, and on Windows a button opens Windows' settings at the page of the
    /// location when it was refused. Nothing stands in for the service (rule LO4): the line says
    /// no more than what was found.
    pub fn with_system_trouble(mut self, system: System, trouble: Trouble) -> Panel {
        let Some(section) = self
            .sections
            .iter_mut()
            .find(|section| section.name == strings::SECTION_MAY_DO)
        else {
            return self;
        };
        let Some(at) = section.rows.iter().position(|row| {
            matches!(
                row,
                Row::Button {
                    control: Control::Remove(Kind::Location),
                    ..
                }
            )
        }) else {
            return self;
        };
        let who = match system {
            System::Windows => permission_words::SYS_NAME_WINDOWS,
            System::Linux => permission_words::SYS_NAME_LINUX,
        };
        let line = permission_words::fill(
            match trouble {
                Trouble::Refused => permission_words::SYS_REFUSED,
                Trouble::Nothing => permission_words::SYS_NOTHING,
            },
            &[("system", who)],
        );
        let row = if system == System::Windows && trouble == Trouble::Refused {
            Row::Button {
                control: Control::OpenSystemSettings,
                beside: Some(line.clone()),
                label: permission_words::SYS_OPEN_SETTINGS.to_owned(),
                name: permission_words::SYS_OPEN_SETTINGS.to_owned(),
                description: Some(line),
                expanded: None,
            }
        } else {
            Row::Text(line)
        };
        section.rows.insert(at + 1, row);
        self
    }

    /// The same panel with the section "New tabs" after "Blocking": there when a tab was blocked
    /// on this page or the site is allowed. None for a page that is not from a site, which has no
    /// section "Blocking".
    pub fn with_new_tabs(mut self, blocked: bool, allowed: bool, private: bool) -> Panel {
        let Some(at) = self
            .sections
            .iter()
            .position(|section| section.name == strings::SECTION_BLOCKING)
        else {
            return self;
        };
        if self.view != View::Main || !(blocked || allowed) {
            return self;
        }
        let (said, button) = if allowed {
            (strings::NEW_TAB_ALLOWED, strings::NEW_TAB_REFUSE)
        } else {
            (strings::NEW_TAB_BLOCKED, strings::NEW_TAB_ALLOW)
        };
        let mut rows = vec![
            Row::Title(strings::SECTION_NEW_TABS.to_owned()),
            Row::Text(said.to_owned()),
        ];
        if private {
            rows.push(Row::Text(strings::NEW_TAB_PRIVATE.to_owned()));
        } else {
            rows.push(Row::Button {
                control: Control::NewTabs,
                beside: None,
                label: button.to_owned(),
                name: button.to_owned(),
                description: Some(said.to_owned()),
                expanded: None,
            });
        }
        self.sections.insert(
            at + 1,
            Section {
                name: strings::SECTION_NEW_TABS.to_owned(),
                description: None,
                rows,
            },
        );
        self
    }

    /// The same panel with the section "Embedded sites" after "Blocking": what was refused, and
    /// the button that makes an exception for this site or takes it back. There is none where
    /// nothing was refused and no exception is made, nor for a page that is not from a site.
    pub fn with_embedded(mut self, embedded: Embedded) -> Panel {
        let Some(at) = self
            .sections
            .iter()
            .position(|section| section.name == strings::SECTION_BLOCKING)
        else {
            return self;
        };
        if self.view != View::Main || !(embedded.refused || embedded.excepted) {
            return self;
        }
        let (said, button) = if embedded.excepted {
            (strings::EMBEDDED_ALLOWED, strings::EMBEDDED_REFUSE)
        } else {
            (strings::EMBEDDED_REFUSED, strings::EMBEDDED_ALLOW)
        };
        let mut rows = vec![
            Row::Title(strings::SECTION_EMBEDDED.to_owned()),
            Row::Text(said.to_owned()),
        ];
        if embedded.private {
            rows.push(Row::Text(strings::EMBEDDED_PRIVATE.to_owned()));
        } else {
            rows.push(Row::Button {
                control: Control::Embedded,
                beside: None,
                label: button.to_owned(),
                name: button.to_owned(),
                description: Some(format!("{said} {}", strings::CHANGING_RELOADS)),
                expanded: None,
            });
            rows.push(Row::Text(strings::CHANGING_RELOADS.to_owned()));
        }
        self.sections.insert(
            at + 1,
            Section {
                name: strings::SECTION_EMBEDDED.to_owned(),
                description: None,
                rows,
            },
        );
        self
    }

    fn blocking_section(facts: &Facts<'_>, blocking: Blocking) -> Section {
        let mut rows = Vec::new();
        // Rule SW7: there is a switch only where turning it would do something.
        if matches!(blocking, Blocking::On | Blocking::OffHere) {
            rows.push(Row::Switch {
                label: strings::SWITCH_LABEL,
                on: blocking.is_on(),
                description: strings::CHANGING_RELOADS.to_owned(),
            });
            rows.push(Row::Text(strings::CHANGING_RELOADS.to_owned()));
        }
        let row = count_row(blocking, facts.count);
        if row.show {
            rows.push(Row::Button {
                control: Control::Show,
                beside: Some(row.text.clone()),
                label: strings::SHOW.to_owned(),
                name: strings::SHOW_NAME.to_owned(),
                description: Some(row.text),
                expanded: None,
            });
        } else {
            rows.push(Row::Text(row.text));
        }
        if let Some(waiting) = facts.waiting {
            let line = waiting.line();
            rows.push(Row::Button {
                control: Control::Reload,
                beside: Some(line.clone()),
                label: waiting.button().to_owned(),
                name: waiting.button().to_owned(),
                description: Some(line),
                expanded: None,
            });
        }
        Section {
            name: strings::SECTION_BLOCKING.to_owned(),
            description: None,
            rows,
        }
    }

    fn not_working_section(blocking: Blocking) -> Section {
        let mut rows = vec![Row::Title(strings::SECTION_NOT_WORKING.to_owned())];
        match blocking {
            Blocking::On => rows.push(Row::Button {
                control: Control::StepOne,
                beside: Some(strings::STEP_ONE_NUMBER.to_owned()),
                label: strings::STEP_ONE_BUTTON.to_owned(),
                name: strings::STEP_ONE_BUTTON.to_owned(),
                description: None,
                expanded: None,
            }),
            Blocking::OffHere => rows.push(Row::Text(strings::STEP_ONE_ALREADY_OFF.to_owned())),
            Blocking::OffEverywhere | Blocking::NotWorking => {
                rows.push(Row::Text(strings::STEP_ONE_NOT_ON.to_owned()))
            },
        }
        // Step 2 is a button whether or not step 1 was taken (section 5.6 of the site button's
        // specification): it opens the report, which sends nothing (NR1).
        rows.push(Row::Button {
            control: Control::StepTwo,
            beside: Some(strings::STEP_TWO_BESIDE.to_owned()),
            label: strings::STEP_TWO_BUTTON.to_owned(),
            name: strings::STEP_TWO_BUTTON.to_owned(),
            description: None,
            expanded: None,
        });
        Section {
            name: strings::SECTION_NOT_WORKING.to_owned(),
            description: None,
            rows,
        }
    }

    /// The one button about what the site has stored (rule SD1). It is there also when the site
    /// has stored nothing that the engine lists: the engine does not list cached files.
    fn site_data_section() -> Section {
        Section {
            name: strings::SECTION_SITE_DATA.to_owned(),
            description: None,
            rows: vec![Row::Button {
                control: Control::ClearData,
                beside: None,
                label: strings::CLEAR_SITE_DATA.to_owned(),
                name: strings::CLEAR_SITE_DATA.to_owned(),
                description: None,
                expanded: None,
            }],
        }
    }

    /// The same panel with what a private window adds under that button (rule SD7).
    pub fn with_private_site_data(mut self, private: bool) -> Panel {
        if private &&
            self.view == View::Main &&
            let Some(section) = self
                .sections
                .iter_mut()
                .find(|section| section.name == strings::SECTION_SITE_DATA)
        {
            section.description = Some(strings::CLEAR_PRIVATE.to_owned());
            section
                .rows
                .push(Row::Text(strings::CLEAR_PRIVATE.to_owned()));
            if let Some(Row::Button { description, .. }) = section.rows.first_mut() {
                *description = Some(strings::CLEAR_PRIVATE.to_owned());
            }
        }
        self
    }

    /// The question before the site's data is cleared, which replaces the panel's contents
    /// (rules SD3 and SA10). The keyboard starts on "Cancel", whose description is the whole
    /// question, so that it is heard there.
    fn clear_view(site: &str) -> Panel {
        let heading = strings::clear_question(site);
        let explanation = strings::clear_explanation(site);
        let button = |control, words: &str, description: String| Row::Button {
            control,
            beside: None,
            label: words.to_owned(),
            name: words.to_owned(),
            description: Some(description),
            expanded: None,
        };
        let rows = vec![
            Row::Text(explanation.clone()),
            button(
                Control::ClearCancel,
                strings::CLEAR_CANCEL,
                format!("{heading} {explanation}"),
            ),
            button(
                Control::ClearConfirm,
                strings::CLEAR_CONFIRM,
                explanation.clone(),
            ),
        ];
        Panel {
            view: View::Clear,
            heading,
            under_heading: Vec::new(),
            description: explanation,
            sections: vec![Section {
                name: strings::SECTION_SITE_DATA.to_owned(),
                description: None,
                rows,
            }],
        }
    }

    /// The last part of the panel: the way to the settings for all sites (rule SD8).
    fn settings_section() -> Section {
        Section {
            name: strings::SECTION_SETTINGS.to_owned(),
            description: None,
            rows: vec![Row::Button {
                control: Control::Settings,
                beside: None,
                label: strings::SETTINGS_FOR_ALL.to_owned(),
                name: strings::SETTINGS_FOR_ALL.to_owned(),
                description: None,
                expanded: None,
            }],
        }
    }

    /// The list of what was blocked (section 8), which replaces the panel's contents.
    fn list_view(
        facts: &Facts<'_>,
        heading: String,
        under_heading: Vec<String>,
        list: &BlockedList,
    ) -> Panel {
        let summary = list.summary();
        let mut rows = vec![
            Row::Title(strings::LIST_TITLE.to_owned()),
            Row::Button {
                control: Control::Back,
                beside: None,
                label: strings::BACK.to_owned(),
                name: strings::BACK.to_owned(),
                description: None,
                expanded: None,
            },
        ];
        // Rule SL5: the rows do not move while they are read.
        let more = facts.count.saturating_sub(list.count);
        if more > 0 {
            let line = strings::more_blocked_since(more);
            rows.push(Row::Button {
                control: Control::UpdateList,
                beside: Some(line.clone()),
                label: strings::UPDATE_LIST.to_owned(),
                name: strings::UPDATE_LIST.to_owned(),
                description: Some(line),
                expanded: None,
            });
        }
        rows.push(Row::Text(summary.clone()));
        rows.push(Row::Button {
            control: Control::CopyList,
            beside: None,
            label: strings::COPY_LIST.to_owned(),
            name: strings::COPY_LIST.to_owned(),
            description: None,
            expanded: None,
        });
        for (index, group) in list.groups.iter().enumerate() {
            let open = facts.open.contains(&index);
            rows.push(Row::Button {
                control: Control::Site(index),
                beside: None,
                label: format!("{}   {}", group.site, group.count),
                name: strings::site_row_name(&group.site, group.count),
                description: None,
                expanded: Some(open),
            });
            if open {
                for entry in &group.entries {
                    rows.push(Row::Address {
                        kind: kind_word(entry.kind),
                        address: entry.address.clone(),
                        times: (entry.times > 1).then(|| strings::times(entry.times)),
                    });
                }
            }
        }
        if let Some(line) = list.not_listed() {
            rows.push(Row::Text(line));
        }
        Panel {
            view: View::List,
            heading,
            under_heading,
            description: summary.clone(),
            sections: vec![Section {
                name: strings::LIST_TITLE.to_owned(),
                description: Some(summary),
                rows,
            }],
        }
    }

    /// The controls of the panel, in the order they are drawn: the order Tab goes through them
    /// (section 9.1).
    pub fn controls(&self) -> Vec<Control> {
        self.sections
            .iter()
            .flat_map(|section| section.rows.iter())
            .filter_map(|row| match row {
                Row::Switch { .. } => Some(Control::Switch),
                Row::Button { control, .. } => Some(*control),
                _ => None,
            })
            .collect()
    }

    /// Every word the panel can show, announce or describe, for the test that none mentions a
    /// donation (rule SP11).
    pub fn every_word(&self) -> Vec<String> {
        let mut words = vec![self.heading.clone(), self.description.clone()];
        words.extend(self.under_heading.iter().cloned());
        for section in &self.sections {
            words.push(section.name.clone());
            words.extend(section.description.iter().cloned());
            for row in &section.rows {
                match row {
                    Row::Text(text) | Row::Title(text) => words.push(text.clone()),
                    Row::Switch {
                        label, description, ..
                    } => {
                        words.push((*label).to_owned());
                        words.push(description.clone());
                    },
                    Row::Button {
                        beside,
                        label,
                        name,
                        description,
                        ..
                    } => {
                        words.extend(beside.iter().cloned());
                        words.push(label.clone());
                        words.push(name.clone());
                        words.extend(description.iter().cloned());
                    },
                    Row::Address {
                        kind,
                        address,
                        times,
                    } => {
                        words.push((*kind).to_owned());
                        words.push(address.clone());
                        words.extend(times.iter().cloned());
                    },
                }
            }
        }
        words
    }
}

#[cfg(test)]
mod tests {
    use preck_blocker::policy::Cause;
    use preck_blocker::{Answer, RequestKind};

    use super::*;
    use crate::counter::Counter;

    fn facts<'a>(
        address: &'a str,
        connection: Connection,
        blocking: Option<Blocking>,
        count: u32,
    ) -> Facts<'a> {
        Facts {
            address,
            connection,
            blocking,
            count,
            waiting: None,
            view: View::Main,
            list: None,
            open: &[],
        }
    }

    fn texts(panel: &Panel) -> Vec<String> {
        panel
            .sections
            .iter()
            .flat_map(|section| section.rows.iter())
            .filter_map(|row| match row {
                Row::Text(text) | Row::Title(text) => Some(text.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn the_row_of_the_location_has_a_line_and_a_button_under_it_while_no_place_is_chosen() {
        use crate::permission::{Remembered, RowState};
        let panel = || {
            Panel::new(&facts(
                "https://www.example.org/guide/start",
                Connection::Encrypted,
                Some(Blocking::On),
                0,
            ))
        };
        let allowed = [RowFacts {
            kind: Kind::Location,
            state: RowState::Remembered(Remembered::Always),
        }];
        let controls = |panel: &Panel| panel.controls();

        // No place: the row, its button "Remove", then the line and "Choose a place".
        let with = panel().with_permissions(&allowed, 8, true);
        assert_eq!(
            controls(&with)
                .into_iter()
                .filter(|control| matches!(control, Control::Remove(_) | Control::ChoosePlace))
                .collect::<Vec<_>>(),
            [Control::Remove(Kind::Location), Control::ChoosePlace]
        );
        let button = with
            .sections
            .iter()
            .flat_map(|section| section.rows.iter())
            .find_map(|row| match row {
                Row::Button {
                    control: Control::ChoosePlace,
                    beside,
                    label,
                    name,
                    ..
                } => Some((beside.clone(), label.clone(), name.clone())),
                _ => None,
            })
            .expect("the button");
        assert_eq!(
            button,
            (
                Some("No place chosen".to_owned()),
                "Choose a place".to_owned(),
                "Choose a place".to_owned()
            )
        );

        // A place is chosen: the row is as it was.
        let without = panel().with_permissions(&allowed, 8, false);
        assert!(!controls(&without).contains(&Control::ChoosePlace));

        // A site that was blocked, or asked and not answered, is not told that no place is
        // chosen: that is for a site that is allowed.
        for state in [
            RowState::Remembered(Remembered::Block),
            RowState::Asked,
            RowState::TakenBack,
        ] {
            let rows = [RowFacts {
                kind: Kind::Location,
                state,
            }];
            let panel = panel().with_permissions(&rows, 8, true);
            assert!(
                !controls(&panel).contains(&Control::ChoosePlace),
                "{state:?}"
            );
        }
        // Nor does another kind get the line.
        let rows = [RowFacts {
            kind: Kind::Notifications,
            state: RowState::Remembered(Remembered::Always),
        }];
        let panel = panel().with_permissions(&rows, 8, true);
        assert!(!controls(&panel).contains(&Control::ChoosePlace));
    }

    #[test]
    fn new_tabs_has_a_section_where_one_was_blocked_or_the_site_is_allowed() {
        let panel = || {
            Panel::new(&facts(
                "https://www.example.org/guide/start",
                Connection::Encrypted,
                Some(Blocking::On),
                0,
            ))
        };
        let button = |panel: &Panel| panel.controls().contains(&Control::NewTabs);
        assert_eq!(panel().with_new_tabs(false, false, false), panel());

        let blocked = panel().with_new_tabs(true, false, false);
        assert!(button(&blocked));
        assert!(texts(&blocked).contains(&strings::NEW_TAB_BLOCKED.to_owned()));

        let allowed = panel().with_new_tabs(false, true, false);
        assert!(button(&allowed));
        assert!(texts(&allowed).contains(&strings::NEW_TAB_ALLOWED.to_owned()));

        // A private window has no way to allow a site.
        let private = panel().with_new_tabs(true, false, true);
        assert!(!button(&private));
        assert!(texts(&private).contains(&strings::NEW_TAB_PRIVATE.to_owned()));
    }

    #[test]
    fn the_panel_of_section_5_1_has_its_sections_in_their_fixed_order() {
        let panel = Panel::new(&facts(
            "https://www.example.org/guide/start",
            Connection::Encrypted,
            Some(Blocking::On),
            11,
        ));
        assert_eq!(panel.heading, "example.org");
        assert_eq!(panel.under_heading, ["You are on www.example.org"]);
        let names: Vec<&str> = panel.sections.iter().map(|s| s.name.as_str()).collect();
        // Rule SP4: who (the heading), the connection, blocking, what the site may do, "Site
        // not working?", the site's data and the settings.
        assert_eq!(
            names,
            [
                "Connection",
                "Blocking",
                "What this site may do",
                "Site not working?",
                "Site data",
                "Settings"
            ]
        );
        assert_eq!(
            panel.controls(),
            [
                Control::Switch,
                Control::Show,
                Control::StepOne,
                Control::StepTwo,
                Control::ClearData,
                Control::Settings
            ]
        );
        let connection = &panel.sections[0];
        assert_eq!(
            connection.rows,
            [
                Row::Text("The connection is encrypted.".to_owned()),
                Row::Text("What you send and receive cannot be read or changed on the way. This says nothing about who runs the site.".to_owned()),
            ]
        );
    }

    #[test]
    fn the_panel_describes_itself_with_the_connection_and_blocking_as_rule_sa4_says() {
        let panel = Panel::new(&facts(
            "https://example.org/guide/start",
            Connection::Encrypted,
            Some(Blocking::On),
            11,
        ));
        assert_eq!(
            panel.description,
            "The connection is encrypted. Blocking is on. 11 requests blocked on this page."
        );
        // The two lines about the connection are the description of the group.
        assert_eq!(
            panel.sections[0].description.as_deref(),
            Some(
                "The connection is encrypted. What you send and receive cannot be read or changed on the way. This says nothing about who runs the site."
            )
        );
    }

    #[cfg(feature = "window")]
    #[test]
    fn the_knob_of_the_panels_switch_slides() {
        use std::time::{Duration, Instant};

        use crate::animate::tests::Held;
        use crate::look::{Colours, Scheme, System, Variant};

        let paint = crate::paint::Paint::new(Colours::new(
            Scheme::Fjord,
            Variant::Light,
            &System::default(),
        ));
        let drawn = |blocking| {
            let panel = Panel::new(&facts(
                "https://example.org/",
                Connection::Encrypted,
                Some(blocking),
                0,
            ));
            crate::site_view::panel(paint, &panel, 1.0, crate::focus::Focus::Page, |_| 1)
        };
        let start = Instant::now();
        let mut held = Held::new(drawn(Blocking::On));
        assert!(!held.picture(start, None), "at rest");
        held = held.view(drawn(Blocking::OffHere));
        assert!(
            held.picture(start + Duration::from_millis(1), None),
            "it slides"
        );
        assert!(!held.picture(start + Duration::from_secs(1), None));
    }

    #[test]
    fn the_blocking_section_has_a_switch_a_row_and_show() {
        let panel = Panel::new(&facts(
            "https://example.org/",
            Connection::Encrypted,
            Some(Blocking::On),
            1204,
        ));
        let blocking = &panel.sections[1];
        assert_eq!(
            blocking.rows[0],
            Row::Switch {
                label: "Block ads and trackers on this site",
                on: true,
                description: "Changing this reloads the page.".to_owned()
            }
        );
        assert_eq!(
            blocking.rows[1],
            Row::Text("Changing this reloads the page.".to_owned())
        );
        let Row::Button {
            beside,
            label,
            name,
            description,
            ..
        } = &blocking.rows[2]
        else {
            panic!("a button: {:?}", blocking.rows[2]);
        };
        assert_eq!(
            beside.as_deref(),
            Some("1,204 requests blocked on this page")
        );
        assert_eq!(label, "Show");
        // Rule SA5: the name begins with the word that is drawn, and the sentence beside it is
        // its description.
        assert_eq!(name, "Show what was blocked");
        assert_eq!(
            description.as_deref(),
            Some("1,204 requests blocked on this page")
        );
    }

    #[test]
    fn nothing_blocked_has_no_show() {
        let panel = Panel::new(&facts(
            "https://example.org/",
            Connection::Encrypted,
            Some(Blocking::On),
            0,
        ));
        assert!(!panel.controls().contains(&Control::Show));
        assert!(texts(&panel).contains(&"Nothing blocked on this page so far.".to_owned()));
    }

    #[test]
    fn when_blocking_is_off_for_this_site_the_switch_is_off_and_step_one_is_a_sentence() {
        let panel = Panel::new(&facts(
            "https://shop.example.net/basket",
            Connection::Encrypted,
            Some(Blocking::OffHere),
            0,
        ));
        let Row::Switch { on, label, .. } = &panel.sections[1].rows[0] else {
            panic!("the switch is there");
        };
        assert!(!on);
        // Rule SP5: the label does not change with the state.
        assert_eq!(*label, "Block ads and trackers on this site");
        // "Tell us about it" is the only other control (step 2, rule SP11).
        assert_eq!(
            panel.controls(),
            [
                Control::Switch,
                Control::StepTwo,
                Control::ClearData,
                Control::Settings
            ]
        );
        let words = texts(&panel);
        assert!(words.contains(&"Nothing is blocked on this site.".to_owned()));
        assert!(words.contains(&"1. Blocking is already off for this site.".to_owned()));
    }

    #[test]
    fn when_blocking_is_off_for_all_sites_or_does_not_work_there_is_no_switch() {
        for (blocking, line) in [
            (
                Blocking::OffEverywhere,
                "Blocking is turned off for all sites.",
            ),
            (
                Blocking::NotWorking,
                "Blocking is not working: its lists could not be loaded.",
            ),
        ] {
            let panel = Panel::new(&facts(
                "https://example.org/",
                Connection::Encrypted,
                Some(blocking),
                0,
            ));
            assert_eq!(
                panel.controls(),
                [Control::StepTwo, Control::ClearData, Control::Settings],
                "{blocking:?}"
            );
            let words = texts(&panel);
            assert!(words.contains(&line.to_owned()), "{blocking:?}");
            assert!(words.contains(&"1. Blocking is not on.".to_owned()));
        }
    }

    #[test]
    fn a_page_loaded_under_the_other_setting_has_its_line_and_a_reload_button() {
        let mut page = facts(
            "https://example.org/",
            Connection::Encrypted,
            Some(Blocking::OffHere),
            0,
        );
        page.waiting = Some(Waiting {
            now_on: false,
            form: false,
        });
        let panel = Panel::new(&page);
        assert!(panel.controls().contains(&Control::Reload));
        let line = "This page was loaded with blocking on. Reload it to load what was blocked.";
        assert!(panel.sections[1].rows.iter().any(|row| matches!(
            row,
            Row::Button { control: Control::Reload, beside: Some(beside), description: Some(description), label, .. }
                if beside == line && description == line && label == "Reload"
        )));
    }

    #[test]
    fn a_page_that_is_not_from_a_site_has_the_heading_and_the_two_lines() {
        for (address, connection, heading) in [
            (
                "file:///home/ana/notes/draft.html",
                Connection::File,
                "File on this computer",
            ),
            ("about:blank", Connection::Browser, "Page of the browser"),
            ("data:text/html,x", Connection::Data, "Page without a site"),
            (
                "blob:null/3f1c6b1e-8a52-4d0e-9f0b-2f6a1c7d9e10",
                Connection::UnknownMaker,
                "Page without a site",
            ),
            (
                "https://example.org/",
                Connection::Failed,
                "Page not loaded",
            ),
        ] {
            let panel = Panel::new(&facts(address, connection, None, 0));
            assert_eq!(panel.heading, heading, "{address}");
            assert_eq!(panel.sections.len(), 1, "{address}");
            assert_eq!(panel.sections[0].name, "Connection");
            assert!(panel.controls().is_empty(), "{address}");
            assert!(panel.under_heading.is_empty(), "{address}");
            // The description is the first line only.
            assert_eq!(panel.description, connection.lines("example.org").0);
        }
    }

    #[test]
    fn a_page_that_is_not_from_a_site_shows_no_blocking_whatever_it_is_given() {
        let panel = Panel::new(&facts(
            "file:///tmp/a.html",
            Connection::File,
            Some(Blocking::On),
            9,
        ));
        assert_eq!(panel.sections.len(), 1);
    }

    #[test]
    fn a_host_with_no_site_name_is_its_own_heading_with_no_second_line() {
        let panel = Panel::new(&facts(
            "http://192.168.1.1/admin",
            Connection::NotEncrypted,
            Some(Blocking::On),
            0,
        ));
        assert_eq!(panel.heading, "192.168.1.1");
        assert!(panel.under_heading.is_empty());
        assert!(
            panel
                .description
                .starts_with("The connection is not encrypted. Blocking is on.")
        );
    }

    #[test]
    fn the_list_of_what_was_blocked_replaces_the_contents() {
        let mut counter = Counter::new();
        for (address, kind) in [
            ("https://ads.example.net/banner.js", RequestKind::Script),
            ("https://ads.example.net/banner.js", RequestKind::Script),
            ("https://tracker.example/pixel.gif?n=1", RequestKind::Image),
        ] {
            counter.answered(Cause::Page, Answer::Stop, kind, address);
        }
        let list = counter.list();
        let mut page = facts(
            "https://example.org/",
            Connection::Encrypted,
            Some(Blocking::On),
            counter.count(),
        );
        page.view = View::List;
        page.list = Some(&list);
        let open = [0];
        page.open = &open;
        let panel = Panel::new(&page);
        assert_eq!(panel.view, View::List);
        assert_eq!(panel.sections.len(), 1);
        assert_eq!(panel.sections[0].name, "Blocked on this page");
        assert_eq!(
            panel.sections[0].description.as_deref(),
            Some("3 requests to 2 sites were blocked on this page.")
        );
        assert_eq!(
            panel.controls(),
            [
                Control::Back,
                Control::CopyList,
                Control::Site(0),
                Control::Site(1)
            ]
        );
        // The first site is open: its address is a row, with how many times.
        let rows = &panel.sections[0].rows;
        assert!(rows.iter().any(|row| matches!(
            row,
            Row::Address { kind: "script", address, times: Some(times) }
                if address == "https://ads.example.net/banner.js" && times == "2 times"
        )));
        // The second is closed: its address is not.
        assert!(!rows.iter().any(|row| matches!(
            row,
            Row::Address { address, .. } if address.contains("tracker.example")
        )));
        // A site row is a button that says whether it is open, named for the site and the count.
        assert!(rows.iter().any(|row| matches!(
            row,
            Row::Button { control: Control::Site(0), name, expanded: Some(true), .. }
                if name == "example.net, 2 requests"
        )));
    }

    #[test]
    fn rows_that_do_not_move_while_the_list_is_read() {
        let mut counter = Counter::new();
        counter.answered(
            Cause::Page,
            Answer::Stop,
            RequestKind::Script,
            "https://ads.example.net/a.js",
        );
        let list = counter.list();
        for n in 0..3 {
            counter.answered(
                Cause::Page,
                Answer::Stop,
                RequestKind::Script,
                &format!("https://ads.example.net/{n}.js"),
            );
        }
        let mut page = facts(
            "https://example.org/",
            Connection::Encrypted,
            Some(Blocking::On),
            counter.count(),
        );
        page.view = View::List;
        page.list = Some(&list);
        let panel = Panel::new(&page);
        // The list is the one that was opened, and a line with a button says what came after.
        assert_eq!(
            panel.sections[0].description.as_deref(),
            Some("1 request to 1 site was blocked on this page.")
        );
        assert!(panel.controls().contains(&Control::UpdateList));
        assert!(
            texts(&panel)
                .iter()
                .all(|text| !text.contains("4 requests"))
        );
        let line = "3 more blocked since this list was opened.";
        assert!(panel.sections[0].rows.iter().any(|row| matches!(
            row,
            Row::Button { control: Control::UpdateList, beside: Some(beside), .. } if beside == line
        )));
    }

    #[test]
    fn nothing_the_panel_can_show_mentions_donations_or_calls_a_site_safe() {
        let mut counter = Counter::new();
        counter.answered(
            Cause::Page,
            Answer::Stop,
            RequestKind::Script,
            "https://ads.example.net/a.js",
        );
        let list = counter.list();
        let open = [0];
        for connection in Connection::ALL {
            for blocking in [
                None,
                Some(Blocking::On),
                Some(Blocking::OffHere),
                Some(Blocking::OffEverywhere),
                Some(Blocking::NotWorking),
            ] {
                for view in [View::Main, View::List] {
                    let mut page = facts("https://example.org/", connection, blocking, 1);
                    page.view = view;
                    page.list = Some(&list);
                    page.open = &open;
                    page.waiting = Some(Waiting {
                        now_on: true,
                        form: true,
                    });
                    for word in Panel::new(&page).every_word() {
                        let lower = word.to_lowercase();
                        // Rule SP11, and rule SC4: nothing is called safe, trusted or protected.
                        assert!(!lower.contains("donat"), "{word}");
                        for forbidden in ["safe", "secure site", "trusted", "protected"] {
                            assert!(!lower.contains(forbidden), "{word}: {forbidden}");
                        }
                    }
                }
            }
        }
    }
}
