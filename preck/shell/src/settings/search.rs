// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Finding a setting (section 6 of `docs/design/ux/settings.md`: rules EF1 to EF12). A text is
//! taken as its words; a setting is found when every word typed begins a word of it. It is done
//! on the computer and sends nothing.

use super::keys::Keymap;
use super::profile::{Context, Profile};
use super::tree::{Kind, Thing, shown_things};
use crate::strings::settings as words;

/// Rule EF2: a text as its words. Capitals and accents are ignored, anything that is not a
/// letter or a digit divides, and an apostrophe with its "s" is dropped.
pub fn words_of(text: &str) -> Vec<String> {
    let mut folded = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\'' || c == '\u{2019}' {
            // "'s" at the end of a word is dropped; any other apostrophe too.
            if chars.peek() == Some(&'s') {
                let mut ahead = chars.clone();
                ahead.next();
                let ends = ahead.peek().is_none_or(|next| !next.is_alphanumeric());
                if ends {
                    chars.next();
                }
            }
            continue;
        }
        fold_into(c, &mut folded);
    }
    folded
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_owned)
        .collect()
}

/// A letter with its accent taken off, in lower case.
fn fold_into(c: char, out: &mut String) {
    for lower in c.to_lowercase() {
        let plain = match lower {
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => "a",
            'ç' | 'ć' | 'č' | 'ĉ' | 'ċ' => "c",
            'ď' | 'đ' => "d",
            'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => "e",
            'ğ' | 'ĝ' | 'ġ' | 'ģ' => "g",
            'ì' | 'í' | 'î' | 'ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' => "i",
            'ł' | 'ĺ' | 'ľ' | 'ļ' => "l",
            'ñ' | 'ń' | 'ň' | 'ņ' => "n",
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ŏ' | 'ő' => "o",
            'ř' | 'ŕ' | 'ŗ' => "r",
            'ś' | 'š' | 'ş' | 'ŝ' => "s",
            'ť' | 'ţ' => "t",
            'ù' | 'ú' | 'û' | 'ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => "u",
            'ý' | 'ÿ' => "y",
            'ź' | 'ż' | 'ž' => "z",
            'ß' => "ss",
            'æ' => "ae",
            'œ' => "oe",
            // A combining accent is dropped.
            '\u{0300}'..='\u{036f}' => "",
            other => {
                out.push(other);
                continue;
            },
        };
        out.push_str(plain);
    }
}

/// Rule EF3: every typed word begins some word.
fn starts_one_of(typed: &[String], candidates: &[String]) -> bool {
    typed.iter().all(|typed| {
        candidates
            .iter()
            .any(|word| word.starts_with(typed.as_str()))
    })
}

/// Rule EF7: words for which there is no setting, and the sentence that says why.
pub const NO_SETTING: [(&str, &[&str]); 8] = [
    (
        words::NONE_LANGUAGE,
        &[
            "language",
            "languages",
            "translate",
            "translation",
            "locale",
            "english",
        ],
    ),
    (
        words::NONE_TELEMETRY,
        &[
            "telemetry",
            "analytics",
            "usage data",
            "data collection",
            "diagnostic",
        ],
    ),
    (
        words::NONE_ACCOUNT,
        &[
            "account",
            "sync",
            "synchronise",
            "synchronize",
            "sign in to the browser",
            "profile sync",
        ],
    ),
    (words::NONE_CRASH, &["crash", "crashes", "crash report"]),
    (
        words::NONE_TABS,
        &[
            "vertical",
            "sidebar",
            "side panel",
            "tab position",
            "tabs on the side",
        ],
    ),
    (
        words::NONE_EXTENSIONS,
        &[
            "extension",
            "extensions",
            "add-on",
            "addon",
            "addons",
            "plugin",
            "plugins",
        ],
    ),
    (
        words::NONE_PASSWORDS,
        &["password", "passwords", "autofill", "passkey"],
    ),
    (
        words::NONE_VIDEO,
        &["protected video", "drm", "widevine", "playready"],
    ),
];

/// Rule EF8: the button "Put all settings back" is found by these words and its own.
fn reset_words() -> Vec<String> {
    words_of(&format!(
        "{} reset restore default defaults factory original undo",
        words::RESET_BUTTON
    ))
}

/// What a search found.
#[derive(Clone, Debug, Default)]
pub struct Found {
    pub typed: Vec<String>,
    /// The things found, in the order of the page (rule EF5).
    pub found: Vec<&'static Thing>,
    /// The sentences of rule EF7 that come with the line.
    pub none: Vec<&'static str>,
    /// The button "Put all settings back" is shown too (rule EF8).
    pub button: bool,
    /// The line above the results (rules EF5, EF6).
    pub line: Option<String>,
}

/// Rule EF3: everything of a thing that is searched, with the engine's name in its place.
pub fn searched_text(
    context: &Context,
    keymap: &Keymap,
    profile: &Profile,
    thing: &Thing,
) -> String {
    let mut parts: Vec<String> = vec![
        thing.cat.name().to_owned(),
        thing.group.to_owned(),
        thing.name.to_owned(),
        thing.says.to_owned(),
    ];
    parts.extend(
        thing
            .extra
            .iter()
            .filter(|line| context.build.says(line))
            .map(|line| (*line).to_owned()),
    );
    parts.extend(thing.values.iter().map(|(_, words)| (*words).to_owned()));
    if thing.id == "search.engine" {
        parts.extend(context.engines.iter().map(|engine| engine.name.clone()));
    }
    parts.extend(thing.words.iter().map(|word| (*word).to_owned()));
    if thing.kind == Kind::List && thing.control == super::tree::Control::List {
        match thing.id {
            "site_data.keep_for_sites" => parts.extend(profile.lists.keep.iter().cloned()),
            "blocking.off_for_sites" => parts.extend(profile.lists.off_sites.iter().cloned()),
            "cookies.third_party_sites" => parts.extend(profile.lists.excepted.iter().cloned()),
            "windows.popup_sites" => parts.extend(profile.lists.popups.iter().cloned()),
            _ => parts.extend(
                profile
                    .lists
                    .answers
                    .iter()
                    .map(|a| format!("{} {} {}", a.host, a.what, a.state)),
            ),
        }
    }
    if thing.control == super::tree::Control::Keys {
        for command in &keymap.commands {
            parts.push(command.label.clone());
            parts.extend(keymap.keys_of(profile, &command.name));
        }
    }
    if profile.fixed.contains_key(thing.id) {
        parts.extend(
            [
                words::FIXED_LINE,
                "administrator",
                "managed",
                "locked",
                "policy",
            ]
            .into_iter()
            .map(str::to_owned),
        );
    }
    let engine = context
        .engines
        .first()
        .map_or("", |engine| engine.name.as_str());
    words::fill(&parts.join(" "), &[("engine", engine)])
}

/// Rules EF3 to EF10: the things that a text finds, in the order of the page, and the sentences
/// of rule EF7.
pub fn search(context: &Context, keymap: &Keymap, profile: &Profile, text: &str) -> Found {
    let typed = words_of(text);
    if typed.is_empty() {
        return Found::default();
    }
    let found: Vec<&'static Thing> = shown_things()
        .filter(|thing| profile.shown(context, thing))
        .filter(|thing| {
            starts_one_of(
                &typed,
                &words_of(&searched_text(context, keymap, profile, thing)),
            )
        })
        .collect();
    let none = NO_SETTING
        .iter()
        .filter(|(_, phrases)| {
            phrases
                .iter()
                .any(|phrase| starts_one_of(&typed, &words_of(phrase)))
        })
        .map(|(sentence, _)| *sentence)
        .collect();
    let shown_text = text.trim();
    let line = match found.len() {
        0 => words::fill(words::SEARCH_NONE, &[("text", shown_text)]),
        1 => words::fill(words::SEARCH_ONE, &[("text", shown_text)]),
        n => words::fill(
            words::SEARCH_MANY,
            &[("n", &n.to_string()), ("text", shown_text)],
        ),
    };
    let button = starts_one_of(&typed, &reset_words());
    Found {
        typed,
        found,
        none,
        button,
        line: Some(line),
    }
}

/// Rule EF11: the things of section 4.3 that this copy shows, as a search shows them.
pub fn can_leave(context: &Context, profile: &Profile) -> Vec<&'static Thing> {
    shown_things()
        .filter(|thing| thing.can_leave() && profile.shown(context, thing))
        .collect()
}

/// Rule EF5: whether the thing is found only by a line that is folded away, so that it is shown
/// with that line open.
pub fn found_in_folded_line(
    context: &Context,
    keymap: &Keymap,
    profile: &Profile,
    thing: &Thing,
    typed: &[String],
) -> bool {
    if thing.folded.is_empty() {
        return false;
    }
    let mut plain: Vec<String> = vec![
        thing.cat.name().to_owned(),
        thing.group.to_owned(),
        thing.name.to_owned(),
        thing.says.to_owned(),
    ];
    plain.extend(thing.values.iter().map(|(_, words)| (*words).to_owned()));
    plain.extend(thing.words.iter().map(|word| (*word).to_owned()));
    let _ = (keymap, profile);
    let engine = context
        .engines
        .first()
        .map_or("", |engine| engine.name.as_str());
    let plain = words::fill(&plain.join(" "), &[("engine", engine)]);
    !starts_one_of(typed, &words_of(&plain))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::profile::Answer;

    fn lists_profile(context: &Context) -> Profile {
        let mut profile = Profile::new(context);
        profile.lists.keep = vec!["example.org".to_owned()];
        profile.lists.off_sites = vec!["example.net".to_owned()];
        profile.lists.answers = vec![
            Answer {
                host: "meet.example.net".to_owned(),
                what: "Use your camera".to_owned(),
                state: "always allowed".to_owned(),
                last_use: None,
                source: None,
            },
            Answer {
                host: "news.example.org".to_owned(),
                what: "Show notifications".to_owned(),
                state: "blocked".to_owned(),
                last_use: None,
                source: None,
            },
        ];
        profile
    }

    fn names(found: &Found) -> Vec<String> {
        found
            .found
            .iter()
            .map(|thing| format!("{}: {}", thing.cat.name(), thing.name_with("Brave Search")))
            .collect()
    }

    #[test]
    fn a_text_is_its_words() {
        assert_eq!(words_of("User-friendly"), ["user", "friendly"]);
        assert_eq!(words_of("example.org"), ["example", "org"]);
        assert_eq!(words_of("Ctrl+L"), ["ctrl", "l"]);
        assert_eq!(words_of("Naïve CAFÉ"), ["naive", "cafe"]);
        // An apostrophe with its "s" is dropped.
        assert_eq!(
            words_of("the browser's own windows"),
            ["the", "browser", "own", "windows"]
        );
        assert_eq!(words_of("   "), Vec::<String>::new());
    }

    /// The 23 rows of the table of section 6.3: what is typed, the number of things found, and
    /// the line above them with the sentences of rule EF7.
    #[test]
    fn the_twenty_three_rows_of_section_6_3() {
        let context = Context::model();
        let keymap = Keymap::model();
        let plain = lists_profile(&context);
        let mut fixed = Profile::new(&context);
        fixed
            .fixed
            .insert("updates.automatic".to_owned(), "off".to_owned());
        let rows: [(&str, bool, &[&str], &str); 23] = [
            (
                "dark",
                false,
                &["Appearance: Colours"],
                "1 setting matches \"dark\".",
            ),
            (
                "friendly",
                false,
                &["Privacy and protection: Protection mode"],
                "1 setting matches \"friendly\".",
            ),
            (
                "third party",
                false,
                &[
                    "Privacy and protection: Cookies and data of embedded sites",
                    "Privacy and protection: Sites where embedded sites are allowed",
                    "About: Licences and notices",
                ],
                "3 settings match \"third party\".",
            ),
            (
                "https",
                false,
                &["Privacy and protection: Pages without encryption"],
                "1 setting matches \"https\".",
            ),
            (
                "ip",
                false,
                &[
                    "General: Proxy",
                    "Privacy and protection: Keep the blocking lists up to date",
                    "Search: Show suggestions from Brave Search as you type",
                    "About: Check now",
                    "About: Check for updates automatically",
                ],
                "5 settings match \"ip\".",
            ),
            (
                "brave",
                false,
                &[
                    "Search: Search engine",
                    "Search: Show suggestions from Brave Search as you type",
                ],
                "2 settings match \"brave\".",
            ),
            (
                "8 weeks",
                false,
                &["Privacy and protection: Take back an allowance that has not been used for"],
                "1 setting matches \"8 weeks\".",
            ),
            (
                "weeks 8",
                false,
                &["Privacy and protection: Take back an allowance that has not been used for"],
                "1 setting matches \"weeks 8\".",
            ),
            (
                "ctrl l",
                false,
                &["Keyboard: Commands and their keys"],
                "1 setting matches \"ctrl l\".",
            ),
            (
                "example.org",
                false,
                &[
                    "Privacy and protection: Sites to keep",
                    "Privacy and protection: Your answers to sites",
                ],
                "2 settings match \"example.org\".",
            ),
            (
                "meet",
                false,
                &["Privacy and protection: Your answers to sites"],
                "1 setting matches \"meet\".",
            ),
            (
                "shortcut",
                false,
                &["Keyboard: Commands and their keys"],
                "1 setting matches \"shortcut\".",
            ),
            ("reset", false, &[], "No setting matches \"reset\"."),
            (
                "cook",
                false,
                &[
                    "Privacy and protection: Protection mode",
                    "Privacy and protection: Cookies and site data on close",
                    "Privacy and protection: Sites to keep",
                    "Privacy and protection: Cookies and data of embedded sites",
                    "Privacy and protection: Sites where embedded sites are allowed",
                    "Privacy and protection: Clear browsing data",
                ],
                "6 settings match \"cook\".",
            ),
            (
                "sent",
                false,
                &[
                    "General: Show how much was blocked",
                    "Privacy and protection: Your place",
                    "Search: Search engine",
                    "Search: Show suggestions from Brave Search as you type",
                    "About: Report a problem",
                ],
                "5 settings match \"sent\".",
            ),
            (
                "administrator",
                true,
                &["About: Check for updates automatically"],
                "1 setting matches \"administrator\".",
            ),
            (
                "administrator",
                false,
                &[],
                "No setting matches \"administrator\".",
            ),
            (
                "language",
                false,
                &[],
                "No setting matches \"language\". This browser is in English only for now, so it has no language setting.",
            ),
            (
                "telemetry",
                false,
                &[],
                "No setting matches \"telemetry\". This browser has no telemetry, so there is no setting for it.",
            ),
            (
                "crash",
                false,
                &["General: When the browser starts, open"],
                "1 setting matches \"crash\". A crash report is sent only if you say yes after a crash, each time; there is no setting for it.",
            ),
            (
                "protected video",
                false,
                &[],
                "No setting matches \"protected video\". This browser cannot play protected video yet.",
            ),
            ("donate", false, &[], "No setting matches \"donate\"."),
            ("xyzzy", false, &[], "No setting matches \"xyzzy\"."),
        ];
        for (number, (typed, in_fixed, finds, said)) in rows.into_iter().enumerate() {
            let row = number + 1;
            let profile = if in_fixed { &fixed } else { &plain };
            let result = search(&context, &keymap, profile, typed);
            let mut line = result.line.clone().unwrap_or_default();
            for sentence in &result.none {
                line.push(' ');
                line.push_str(sentence);
            }
            assert_eq!(names(&result), finds, "row {row}: {typed:?} finds");
            assert_eq!(line, said, "row {row}: {typed:?} says");
            assert_eq!(result.button, typed == "reset", "row {row}: the button");
        }
    }

    /// Rule EF3, and the criterion of issue #79: any one word of a name or a description finds
    /// its setting. The model tried 1,196 words; so does this, on the same tree.
    #[test]
    fn every_word_of_a_name_or_a_sentence_finds_its_setting() {
        let context = Context::model();
        let keymap = Keymap::model();
        let profile = Profile::new(&context);
        let mut tried = 0;
        for thing in shown_things().filter(|thing| profile.shown(&context, thing)) {
            let mut own_words: Vec<String> = words_of(&thing.name_with("Brave Search"));
            own_words.extend(words_of(&thing.says_with("Brave Search")));
            own_words.extend(thing.words.iter().flat_map(|phrase| words_of(phrase)));
            for word in own_words {
                tried += 1;
                let found = search(&context, &keymap, &profile, &word);
                assert!(
                    found.found.iter().any(|f| f.id == thing.id),
                    "{word:?} does not find {:?}",
                    thing.id
                );
            }
        }
        assert!(tried >= 1_196, "{tried} words tried");
    }

    #[test]
    fn what_is_not_shown_is_not_found() {
        let context = Context::model();
        let keymap = Keymap::model();
        let profile = Profile::new(&context);
        // The two things of no build yet.
        assert!(
            search(&context, &keymap, &profile, "protected")
                .found
                .is_empty()
        );
        assert!(
            search(&context, &keymap, &profile, "fingerprinting")
                .found
                .is_empty()
        );
        // "Check now" where someone else updates the copy, or the file fixes updates to off.
        let mut packaged = context.clone();
        packaged.build.packaged = true;
        let found = search(&packaged, &keymap, &profile, "check now");
        assert!(found.found.iter().all(|thing| thing.id != "check now"));
        assert!(
            search(&packaged, &keymap, &profile, "automatically")
                .found
                .iter()
                .all(|thing| thing.id != "updates.automatic")
        );
        let mut managed = Profile::new(&context);
        managed
            .fixed
            .insert("updates.automatic".to_owned(), "off".to_owned());
        assert!(
            search(&context, &keymap, &managed, "check now")
                .found
                .iter()
                .all(|thing| thing.id != "check now")
        );
    }

    #[test]
    fn the_button_to_put_everything_back_is_found_by_its_own_words_only() {
        let context = Context::model();
        let keymap = Keymap::model();
        let profile = Profile::new(&context);
        for typed in [
            "reset", "restore", "default", "factory", "original", "undo", "put all",
        ] {
            assert!(search(&context, &keymap, &profile, typed).button, "{typed}");
        }
        for typed in ["dark", "cookies", "donate"] {
            assert!(
                !search(&context, &keymap, &profile, typed).button,
                "{typed}"
            );
        }
    }

    #[test]
    fn nothing_typed_finds_nothing_and_says_nothing() {
        let context = Context::model();
        let keymap = Keymap::model();
        let result = search(&context, &keymap, &Profile::new(&context), "  ");
        assert!(result.found.is_empty() && result.line.is_none() && !result.button);
    }

    #[test]
    fn twenty_two_things_can_send_something_and_the_button_shows_them() {
        let context = Context::model();
        let profile = Profile::new(&context);
        assert_eq!(can_leave(&context, &profile).len(), 22);
    }

    #[test]
    fn a_setting_found_only_by_a_folded_line_is_shown_with_it_open() {
        let context = Context::model();
        let keymap = Keymap::model();
        let profile = Profile::new(&context);
        let suggestions = crate::settings::tree::thing("search.suggestions");
        let typed = words_of("ip");
        assert!(found_in_folded_line(
            &context,
            &keymap,
            &profile,
            suggestions,
            &typed
        ));
        let typed = words_of("suggestions");
        assert!(!found_in_folded_line(
            &context,
            &keymap,
            &profile,
            suggestions,
            &typed
        ));
    }

    #[test]
    fn a_word_of_the_second_paragraph_of_what_is_sent_finds_nothing() {
        // It lists what is not sent, and would find the switch for "cookies" and "history".
        let context = Context::model();
        let keymap = Keymap::model();
        let profile = Profile::new(&context);
        let found = search(&context, &keymap, &profile, "history");
        assert!(
            found
                .found
                .iter()
                .all(|thing| thing.id != "search.suggestions")
        );
    }
}
