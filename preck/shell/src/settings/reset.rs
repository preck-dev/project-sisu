// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Putting everything back (section 7 of `docs/design/ux/settings.md`: rules ER1 to ER9). What the
//! question lists, what it warns of, whether it has the box of rule ER6, and what the profile is
//! after the answer.

use super::profile::{Context, Profile};
use super::proxy;
use super::tree::{Back, CHECKS, thing};
use crate::strings::settings as words;

/// What "Put all settings back" would do, as the question of section 7.2 shows it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Plan {
    /// Whether there is a question at all (rule ER7).
    pub asks: bool,
    /// One row for each setting that will change, and one for the keys (rule ER4).
    pub rows: Vec<String>,
    /// What the rows set going (rule ER5).
    pub warnings: Vec<String>,
    /// Which warning stands under which row.
    pub under: Vec<(String, String)>,
    /// The box of rule ER6 is part of the question.
    pub box_shown: bool,
    /// What is not touched, and what stays as it was set (rules ER7, EA7, EU6).
    pub notes: Vec<String>,
    /// The profile afterwards.
    pub after: Profile,
    /// What is said when there is nothing to put back.
    pub line: Option<&'static str>,
    /// The settings that carry the mark and are left alone: the checks that are off by default.
    pub kept: Vec<&'static str>,
}

/// Rules ER3 to ER6: what "Put all settings back" would do. `box_ticked` is the box of rule ER6.
pub fn plan(context: &Context, profile: &Profile, box_ticked: bool) -> Plan {
    let mut rows: Vec<String> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();
    let mut under: Vec<(String, String)> = Vec::new();
    let mut box_shown = false;
    let changed = profile.changed_by_you(context);
    // Rule EU6: a check that is off by default is left as its person set it.
    let stays = |id: &str| thing(id).back == Back::Checks && profile.made_with(id) == "off";
    let kept: Vec<&'static str> = changed
        .iter()
        .map(|thing| thing.id)
        .filter(|id| stays(id))
        .collect();
    let mut after = profile.clone();
    after.keys.clear();
    for entry in &changed {
        // The proxy is left as it is: putting back a setting that someone made to hide their
        // internet address would show it again (rule ER3).
        if stays(entry.id) || entry.back == Back::Kept {
            continue;
        }
        if entry.back == Back::Access {
            box_shown = true;
            if !box_ticked {
                continue;
            }
        }
        let to = profile.usual(context, entry).unwrap_or_default();
        let from = profile.own.get(entry.id).cloned().unwrap_or_default();
        let engine = context.engine_name(profile);
        let row = words::fill(
            words::RESET_ROW,
            &[
                ("name", &entry.name_with(&engine)),
                ("from", &context.words_of(entry, &from)),
                ("to", &context.words_of(entry, &to)),
            ],
        );
        if entry.id == "site_data.clear_on_close" && to == "on" {
            warnings.push(words::RESET_WARN_CLOSE.to_owned());
        }
        if entry.id == "updates.automatic" && to == "on" {
            warnings.push(words::RESET_WARN_UPDATES.to_owned());
        }
        if entry.id == "blocking.update_lists" && to == "on" {
            warnings.push(words::RESET_WARN_LISTS.to_owned());
        }
        if entry.id == "search.engine" {
            warnings.push(words::fill(
                words::RESET_WARN_ENGINE,
                &[("engine", &context.words_of(entry, &to))],
            ));
        }
        if entry.id == "startup.open" && to == "last_tabs" {
            warnings.push(words::RESET_WARN_TABS.to_owned());
        }
        // Rule LO5 of `docs/design/location.md`: what a site was allowed under the system's
        // service is asked again once the position comes from the place.
        if entry.id == "location.source" && from == "system" {
            warnings.push(words::RESET_WARN_SOURCE.to_owned());
        }
        if let Some(last) = warnings.last() &&
            !under.iter().any(|(_, warning)| warning == last)
        {
            under.push((row.clone(), last.clone()));
        }
        rows.push(row);
        after.own.remove(entry.id);
    }
    let keys = profile.keys.len();
    if keys > 0 {
        rows.push(words::fill(words::RESET_KEYS, &[("n", &keys.to_string())]));
    }
    let mut notes = vec![words::fill(
        words::RESET_UNTOUCHED,
        &[("mode", profile.mode.name())],
    )];
    if !profile.fixed.is_empty() {
        notes.push(words::RESET_FIXED.to_owned());
    }
    // Section 7.1: while the choice is not "No proxy", the question says that it is left.
    if context.build.carries(thing(proxy::CHOICE)) &&
        profile.in_force(context, proxy::CHOICE) != proxy::NONE
    {
        notes.push(words::RESET_PROXY_KEPT.to_owned());
    }
    // Rule EU6: the sentence counts a check that is off by default, that this copy shows and
    // that the file does not fix (of which rule EA7 speaks).
    let off_by_default: Vec<&str> = CHECKS
        .into_iter()
        .filter(|id| {
            profile.made_with(id) == "off" &&
                profile.shown(context, thing(id)) &&
                !profile.fixed.contains_key(*id)
        })
        .collect();
    match off_by_default.as_slice() {
        [] => {},
        [_, _] => notes.push(words::RESET_CHECKS.to_owned()),
        ["updates.automatic"] => notes.push(words::RESET_CHECK_UPDATES.to_owned()),
        _ => notes.push(words::RESET_CHECK_LISTS.to_owned()),
    }
    // Rule ER7: no question only when no setting carries the mark and no command has other keys.
    let asks = !rows.is_empty() || box_shown || !kept.is_empty();
    Plan {
        asks,
        box_shown,
        line: (!asks).then_some(words::RESET_NOTHING),
        after: if rows.is_empty() {
            profile.clone()
        } else {
            after
        },
        rows,
        warnings,
        under,
        notes,
        kept,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::profile::Profile;
    use crate::settings::tree::Mode;

    /// A context for a release that has both checks on by default, which no release has until a
    /// qualified lawyer's written answer exists (rule UO2 of own requests).
    fn both_on() -> Context {
        let mut context = Context::model();
        context.release_checks = (true, true);
        context
    }

    fn answers() -> Vec<crate::settings::profile::Answer> {
        vec![
            crate::settings::profile::Answer {
                host: "meet.example.net".to_owned(),
                what: "Use your camera".to_owned(),
                state: "always allowed".to_owned(),
                last_use: None,
                source: None,
            },
            crate::settings::profile::Answer {
                host: "news.example.org".to_owned(),
                what: "Show notifications".to_owned(),
                state: "blocked".to_owned(),
                last_use: None,
                source: None,
            },
        ]
    }

    struct Row<'a> {
        asks: bool,
        says: &'a str,
        rows: &'a str,
        warns: &'a str,
        box_shown: Option<bool>,
        still: &'static [&'static str],
    }

    const COLOURS: &str = "Colours: \"Dark\" becomes \"The same as the system\".";
    const SEARCH: &str = "Search engine: \"Example Search\" becomes \"Brave Search\".";
    const CLOSE: &str = "Cookies and site data on close: \"Kept\" becomes \"Deleted, except for sites you choose to keep\".";

    fn check(number: usize, context: &Context, profile: &Profile, ticked: bool, row: Row<'_>) {
        let todo = plan(context, profile, ticked);
        assert_eq!(todo.asks, row.asks, "row {number}: asks");
        assert_eq!(
            todo.line.unwrap_or_default(),
            row.says,
            "row {number}: says"
        );
        assert_eq!(
            todo.rows.join(" "),
            row.rows,
            "row {number}: the question lists"
        );
        assert_eq!(todo.warnings.join(" "), row.warns, "row {number}: warns");
        if let Some(shown) = row.box_shown {
            assert_eq!(todo.box_shown, shown, "row {number}: the box");
        }
        let still: Vec<&str> = todo
            .after
            .changed_by_you(context)
            .iter()
            .map(|thing| thing.id)
            .collect();
        assert_eq!(still, row.still, "row {number}: still changed");
        assert_eq!(todo.after.mode, profile.mode, "row {number}: the mode");
        assert_eq!(todo.after.lists, profile.lists, "row {number}: the lists");
    }

    /// The fourteen rows of the table of section 7.3.
    #[test]
    fn the_fourteen_rows_of_section_7_3() {
        let context = Context::model();
        let fresh = || Profile::new(&context);
        let none = Row {
            asks: false,
            says: "Nothing to put back: no setting has been changed.",
            rows: "",
            warns: "",
            box_shown: Some(false),
            still: &[],
        };
        // 1
        check(1, &context, &fresh(), false, none);
        // 2
        check(
            2,
            &context,
            &fresh().with_own(&[
                ("search.engine", "Example Search"),
                ("appearance.theme", "dark"),
            ]),
            false,
            Row {
                asks: true,
                says: "",
                rows: &format!("{SEARCH} {COLOURS}"),
                warns: "What you search for will be sent to Brave Search.",
                box_shown: Some(false),
                still: &[],
            },
        );
        // 3
        check(
            3,
            &context,
            &fresh()
                .in_mode(Mode::PrivacyFirst)
                .with_own(&[("site_data.clear_on_close", "off")]),
            false,
            Row {
                asks: true,
                says: "",
                rows: CLOSE,
                warns: "Cookies and site data will again be deleted when you close the browser, and you will be signed out of every site that is not on \"Sites to keep\".",
                box_shown: Some(false),
                still: &[],
            },
        );
        // 4: a release that has both checks on by default; both were turned off.
        let release = both_on();
        check(
            4,
            &release,
            &Profile::new(&release).with_own(&[
                ("updates.automatic", "off"),
                ("blocking.update_lists", "off"),
            ]),
            false,
            Row {
                asks: true,
                says: "",
                rows: "Keep the blocking lists up to date: \"Off\" becomes \"On\". Check for updates automatically: \"Off\" becomes \"On\".",
                warns: "This browser will again ask its makers' server about once a day for newer blocking lists. This browser will again ask its makers' server about once a day whether there is a newer version.",
                box_shown: Some(false),
                still: &[],
            },
        );
        // 5 and 6: zoom at 150%, a stronger focus outline, dark colours.
        let access = fresh().with_own(&[
            ("accessibility.zoom", "150"),
            ("accessibility.strong_focus", "on"),
            ("appearance.theme", "dark"),
        ]);
        check(
            5,
            &context,
            &access,
            false,
            Row {
                asks: true,
                says: "",
                rows: COLOURS,
                warns: "",
                box_shown: Some(true),
                still: &["accessibility.strong_focus", "accessibility.zoom"],
            },
        );
        check(
            6,
            &context,
            &access,
            true,
            Row {
                asks: true,
                says: "",
                rows: &format!(
                    "{COLOURS} Stronger focus outline: \"On\" becomes \"Off\". Zoom for web pages: \"150%\" becomes \"100%\"."
                ),
                warns: "",
                box_shown: Some(true),
                still: &[],
            },
        );
        // 7: only the text size was changed.
        check(
            7,
            &context,
            &fresh().with_own(&[("appearance.text_size", "150")]),
            false,
            Row {
                asks: true,
                says: "",
                rows: "",
                warns: "",
                box_shown: Some(true),
                still: &["appearance.text_size"],
            },
        );
        // 8: a release with both checks on; the file fixes updates to off, the lists' switch was
        // turned off by the person.
        let mut fixed = Profile::new(&release).with_own(&[("blocking.update_lists", "off")]);
        fixed
            .fixed
            .insert("updates.automatic".to_owned(), "off".to_owned());
        check(
            8,
            &release,
            &fixed,
            false,
            Row {
                asks: true,
                says: "",
                rows: "Keep the blocking lists up to date: \"Off\" becomes \"On\".",
                warns: "This browser will again ask its makers' server about once a day for newer blocking lists.",
                box_shown: Some(false),
                still: &[],
            },
        );
        // 9: older than the checks; the person turned updates on, and chose dark colours.
        check(
            9,
            &context,
            &fresh()
                .older()
                .with_own(&[("updates.automatic", "on"), ("appearance.theme", "dark")]),
            false,
            Row {
                asks: true,
                says: "",
                rows: COLOURS,
                warns: "",
                box_shown: Some(false),
                still: &["updates.automatic"],
            },
        );
        // 10: two commands have other keys.
        let mut keys = fresh();
        keys.keys
            .insert("tab.new".to_owned(), vec!["Ctrl+L".to_owned()]);
        keys.keys
            .insert("address.focus".to_owned(), vec!["Alt+D".to_owned()]);
        let todo = plan(&context, &keys, false);
        assert!(todo.asks, "row 10");
        assert_eq!(
            todo.rows,
            ["Keyboard: 2 commands get their own keys back."],
            "row 10"
        );
        assert!(
            todo.after.keys.is_empty(),
            "row 10: a command kept other keys"
        );
        // 11: three sites to keep, two sites where blocking is off, two answers; nothing else.
        let mut lists = fresh();
        lists.lists.keep = vec![
            "example.org".into(),
            "example.net".into(),
            "example.com".into(),
        ];
        lists.lists.off_sites = vec!["example.org".into(), "example.net".into()];
        lists.lists.answers = answers();
        check(11, &context, &lists, false, Row { ..none_row() });
        // 12: older than the checks; the person turned updates on, and nothing else.
        check(
            12,
            &context,
            &fresh().older().with_own(&[("updates.automatic", "on")]),
            false,
            Row {
                asks: true,
                says: "",
                rows: "",
                warns: "",
                box_shown: Some(false),
                still: &["updates.automatic"],
            },
        );
        // 13: a new profile of a release made today; both checks on, and dark colours.
        check(
            13,
            &context,
            &fresh().with_own(&[
                ("updates.automatic", "on"),
                ("blocking.update_lists", "on"),
                ("appearance.theme", "dark"),
            ]),
            false,
            Row {
                asks: true,
                says: "",
                rows: COLOURS,
                warns: "",
                box_shown: Some(false),
                still: &["blocking.update_lists", "updates.automatic"],
            },
        );
        // 14: the same; updates on, and nothing else.
        check(
            14,
            &context,
            &fresh().with_own(&[("updates.automatic", "on")]),
            false,
            Row {
                asks: true,
                says: "",
                rows: "",
                warns: "",
                box_shown: Some(false),
                still: &["updates.automatic"],
            },
        );
    }

    fn none_row() -> Row<'static> {
        Row {
            asks: false,
            says: "Nothing to put back: no setting has been changed.",
            rows: "",
            warns: "",
            box_shown: Some(false),
            still: &[],
        }
    }

    #[test]
    fn the_question_of_section_7_2_names_what_it_does_not_touch() {
        let context = Context::model();
        let profile = Profile::new(&context)
            .in_mode(Mode::PrivacyFirst)
            .with_own(&[
                ("site_data.clear_on_close", "off"),
                ("search.engine", "Example Search"),
                ("updates.automatic", "on"),
                ("appearance.theme", "dark"),
                ("accessibility.zoom", "150"),
            ]);
        let mut profile = profile;
        profile.keys.insert("tab.new".into(), vec!["Ctrl+L".into()]);
        profile
            .keys
            .insert("address.focus".into(), vec!["Alt+D".into()]);
        profile.lists.keep = vec!["example.org".into()];
        let todo = plan(&context, &profile, false);
        assert_eq!(todo.rows.len(), 4);
        assert_eq!(
            todo.rows[3],
            "Keyboard: 2 commands get their own keys back."
        );
        assert_eq!(
            todo.notes[0],
            "Not touched: your protection mode (Privacy first), history, bookmarks, downloads, passwords, cookies and what sites have stored, your answers to sites, and the lists \"Sites to keep\", \"Sites where blocking is off\", \"Sites where embedded sites are allowed\" and \"Sites that may open new tabs\"."
        );
        assert_eq!(
            todo.notes[1],
            "The two checks under About and under Privacy and protection stay as you set them."
        );
        assert_eq!(todo.notes.len(), 2);
        // The warning stands under the row that sets something going (rule ER5).
        assert_eq!(todo.under[0].0, todo.rows[0]);
        assert_eq!(todo.under[0].1, words::RESET_WARN_CLOSE);
        assert_eq!(todo.under[1].0, todo.rows[1]);
        assert_eq!(todo.under.len(), 2);
    }

    #[test]
    fn putting_all_back_leaves_the_proxy_as_it_is_and_says_so() {
        let context = Context::model();
        let profile = Profile::new(&context).with_own(&[
            (proxy::CHOICE, proxy::MANUAL),
            (proxy::SERVER, "socks5://proxy.example:1080"),
            ("appearance.theme", "dark"),
        ]);
        let todo = plan(&context, &profile, false);
        assert_eq!(todo.rows, [COLOURS]);
        for id in [proxy::CHOICE, proxy::SERVER] {
            assert_eq!(todo.after.own.get(id), profile.own.get(id), "{id}");
        }
        assert!(todo.notes.iter().any(|n| n == words::RESET_PROXY_KEPT));
    }

    /// A sweep over profiles, as the model's: what the rules of section 7 promise holds for
    /// each. It is not the model's 51,840 profiles, but the same five kinds of profile, the two
    /// modes, four states of the file, the box, and other keys or none.
    #[test]
    fn a_sweep_of_profiles_keeps_what_section_7_promises() {
        let own_sets: [&[(&str, &str)]; 12] = [
            &[],
            &[("search.engine", "Example Search")],
            &[("search.suggestions", "on")],
            &[("site_data.clear_on_close", "on")],
            &[("site_data.clear_on_close", "off")],
            &[("cookies.third_party", "allowed")],
            &[("updates.automatic", "off")],
            &[("blocking.update_lists", "on")],
            &[("appearance.theme", "dark")],
            &[
                ("accessibility.zoom", "200"),
                ("appearance.text_size", "200"),
            ],
            &[("startup.open", "last_tabs")],
            &[
                ("accessibility.contrast", "high"),
                ("permissions.take_back_after_weeks", "4"),
            ],
        ];
        let files: [&[(&str, &str)]; 4] = [
            &[],
            &[("updates.automatic", "off")],
            &[
                ("updates.automatic", "on"),
                ("blocking.update_lists", "off"),
            ],
            &[("blocking.update_lists", "on")],
        ];
        let releases: [(bool, bool, bool); 5] = [
            (false, false, false),
            (true, true, false),
            (true, false, false),
            (false, true, false),
            (false, false, true),
        ];
        let mut swept = 0;
        for mode in Mode::ALL {
            for a in own_sets {
                for b in own_sets {
                    for (updates, lists, older) in releases {
                        for file in files {
                            for ticked in [false, true] {
                                for keys in [false, true] {
                                    let mut context = Context::model();
                                    context.release_checks = (updates, lists);
                                    let mut profile = Profile::new(&context).in_mode(mode);
                                    if older {
                                        profile = profile.older();
                                    }
                                    for (name, value) in a.iter().chain(b.iter()) {
                                        profile.own.insert((*name).to_owned(), (*value).to_owned());
                                    }
                                    profile.own.retain(|name, value| {
                                        // Only values that differ from the usual one are kept.
                                        profile_usual(&context, mode, older, (updates, lists), name)
                                            != *value
                                    });
                                    for (name, value) in file {
                                        if profile.file_in_force(name, value) {
                                            profile
                                                .fixed
                                                .insert((*name).to_owned(), (*value).to_owned());
                                        }
                                    }
                                    if keys {
                                        profile
                                            .keys
                                            .insert("tab.new".into(), vec!["Ctrl+L".into()]);
                                    }
                                    sweep_one(&context, &profile, ticked);
                                    swept += 1;
                                }
                            }
                        }
                    }
                }
            }
        }
        assert_eq!(swept, 23_040, "profiles swept");
    }

    fn profile_usual(
        context: &Context,
        mode: Mode,
        older: bool,
        checks: (bool, bool),
        name: &str,
    ) -> String {
        let mut c = context.clone();
        c.release_checks = checks;
        let mut p = Profile::new(&c).in_mode(mode);
        if older {
            p = p.older();
        }
        p.usual(&c, thing(name)).unwrap_or_default()
    }

    fn sweep_one(context: &Context, profile: &Profile, ticked: bool) {
        let todo = plan(context, profile, ticked);
        let after = &todo.after;
        assert_eq!(after.mode, profile.mode);
        assert_eq!(after.lists, profile.lists);
        assert_eq!(after.fixed, profile.fixed);
        for id in CHECKS {
            if let Some(value) = profile.fixed.get(id) {
                assert_eq!(
                    &after.in_force(context, id),
                    value,
                    "a fixed setting changed"
                );
            }
            // Rule EU6: putting back never turns on a check that is off by default.
            if profile.made_with(id) == "off" &&
                after.in_force(context, id) == "on" &&
                profile.in_force(context, id) != "on"
            {
                panic!("putting back turned on {id}, which is off by default");
            }
            // Rule EA9: nothing but its person turns on a check that is off by default.
            if profile.made_with(id) == "off" &&
                profile.own.get(id).map(String::as_str) != Some("on") &&
                profile.in_force(context, id) == "on"
            {
                panic!("{id} is on and its person did not turn it on");
            }
        }
        for entry in crate::settings::tree::shown_things().filter(|t| t.is_setting() && !t.no_usual)
        {
            let exempt = profile.fixed.contains_key(entry.id) ||
                (entry.back == Back::Checks && profile.made_with(entry.id) == "off") ||
                (entry.back == Back::Access && !ticked);
            let was = profile.in_force(context, entry.id);
            let is = after.in_force(context, entry.id);
            if exempt {
                assert_eq!(is, was, "{} was to be left alone", entry.id);
            }
            if !exempt && !todo.rows.is_empty() {
                assert_eq!(
                    is,
                    profile.usual(context, entry).unwrap_or_default(),
                    "{} was not put back",
                    entry.id
                );
            }
        }
        // The warnings are there when a setting goes back to something that sets a sending or a
        // deletion going, and only then.
        let closes = profile.in_force(context, "site_data.clear_on_close") != "on" &&
            after.in_force(context, "site_data.clear_on_close") == "on";
        assert_eq!(
            todo.warnings.contains(&words::RESET_WARN_CLOSE.to_owned()),
            closes
        );
        for (id, warning) in [
            ("updates.automatic", words::RESET_WARN_UPDATES),
            ("blocking.update_lists", words::RESET_WARN_LISTS),
        ] {
            let begins =
                profile.in_force(context, id) != "on" && after.in_force(context, id) == "on";
            assert_eq!(todo.warnings.contains(&warning.to_owned()), begins, "{id}");
        }
        if todo.rows.is_empty() {
            assert_eq!(
                after, profile,
                "something changed though the question lists nothing"
            );
        }
        let marked = profile.changed_by_you(context).len() + profile.keys.len();
        assert_eq!(todo.asks, marked > 0, "asks");
        if !todo.rows.is_empty() {
            assert!(after.keys.is_empty(), "a command kept other keys");
        }
        if todo.asks {
            assert!(todo.notes[0].contains(&format!("({})", profile.mode.name())));
            assert_eq!(
                !profile.fixed.is_empty(),
                todo.notes.iter().any(|n| n == words::RESET_FIXED)
            );
            let off: Vec<&str> = CHECKS
                .into_iter()
                .filter(|id| profile.made_with(id) == "off" && !profile.fixed.contains_key(*id))
                .collect();
            let expected = match off.as_slice() {
                [] => None,
                [_, _] => Some(words::RESET_CHECKS),
                ["updates.automatic"] => Some(words::RESET_CHECK_UPDATES),
                _ => Some(words::RESET_CHECK_LISTS),
            };
            for line in [
                words::RESET_CHECKS,
                words::RESET_CHECK_UPDATES,
                words::RESET_CHECK_LISTS,
            ] {
                assert_eq!(
                    todo.notes.iter().any(|n| n == line),
                    expected == Some(line),
                    "the line {line:?}"
                );
            }
        }
        let engine_back =
            profile.in_force(context, "search.engine") != after.in_force(context, "search.engine");
        let warning = words::fill(words::RESET_WARN_ENGINE, &[("engine", "Brave Search")]);
        assert_eq!(todo.warnings.contains(&warning), engine_back);
    }
}
