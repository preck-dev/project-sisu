// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The search engines that can be chosen, what is said of each, and how each gets its privacy
//! level (issue #2666). Every sentence has its source in `docs/design/ux/search-engines.md`.
//!
//! A level is not written down: it follows from three questions, the same for all, answered only
//! from the engine's own privacy policy and its help pages. Nobody can pay for a level or for a place in the list.
//! Nothing here uses the network.

use url::Url;

/// How private an engine is by its own privacy policy and help pages. The order is the order of the list.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Level {
    High,
    Medium,
    Low,
}

impl Level {
    /// The word of the level.
    pub fn word(self) -> &'static str {
        match self {
            Level::High => "High",
            Level::Medium => "Medium",
            Level::Low => "Low",
        }
    }

    /// How many of the three bars of its shape are filled.
    pub fn bars(self) -> usize {
        match self {
            Level::High => 3,
            Level::Medium => 2,
            Level::Low => 1,
        }
    }
}

/// The three questions, in the words the page shows under "How we decide".
pub const QUESTIONS: [&str; 3] = [
    "1. Does it say that searches are not kept together with the IP address or another mark of the person or device?",
    "2. Does it say that it passes neither the IP address (whole or in part) nor such a mark to another company with the search?",
    "3. Does it say that it makes no profile for advertising?",
];

/// Said over the list: whose words the short sentences are.
pub const SHORT_SOURCE: &str = "Each level and sentence follows from the engine's own privacy policy and help pages, as we read them on 1 January 2027.";

pub const HOW_HEADING: &str = "How we decide";
pub const HOW_SOURCE: &str = "The answers come only from each engine's own privacy policy and its help pages on privacy, partners and advertising, read without an account and with optional cookies refused. Where a company has a policy for Europe, we read that one. We do not check what a company does.";
pub const HOW_LEVELS: &str = "High: yes to all three. Medium: yes to question 3, and no or not stated for question 1 or 2. Low: no or not stated for question 3.";

/// One engine of the list.
#[derive(Debug)]
pub struct Engine {
    /// What the setting `search.engine` holds.
    pub id: &'static str,
    pub name: &'static str,
    /// The search address, with no code that names this browser or a partner.
    address: &'static str,
    /// The parameter that takes the words.
    parameter: &'static str,
    /// The answers to [`QUESTIONS`]: "no" and "not stated" are both false.
    pub answers: [bool; 3],
    /// One sentence on why it has its level.
    pub why: &'static str,
    /// The same in at most 60 signs, for its row (issue #2689).
    pub short: &'static str,
    /// What it says it keeps.
    pub keeps: &'static str,
    /// Where its results come from.
    pub results: &'static str,
    /// The country of the company.
    pub country: &'static str,
    /// Its privacy policy.
    pub policy: &'static str,
}

/// The day on which the policies were read.
pub const READ_ON: &str = "1 January 2027";

impl Engine {
    pub fn level(&self) -> Level {
        match self.answers {
            [true, true, true] => Level::High,
            [_, _, true] => Level::Medium,
            [_, _, false] => Level::Low,
        }
    }

    /// The address that a search for `text` loads.
    pub fn search_address(&self, text: &str) -> Url {
        let mut url = Url::parse(self.address).expect("the engine's address is one");
        url.query_pairs_mut().append_pair(self.parameter, text);
        url
    }

    /// The letter in the circle: engines have no logos here.
    pub fn letter(&self) -> char {
        self.name.chars().next().unwrap_or('?')
    }

    /// The level in words, as it is read.
    pub fn level_line(&self) -> String {
        format!("Privacy: {}.", self.level().word())
    }

    /// The lines of its details: what "Details" opens, on the screen and for a screen reader.
    pub fn details(&self) -> Vec<String> {
        vec![
            self.why.to_owned(),
            format!("What it says it keeps: {}", self.keeps),
            format!("Results: {}", self.results),
            format!("Company: {}. Policy read on {READ_ON}.", self.country),
        ]
    }
}

/// The engine that a profile starts with, and that an unknown value gives.
pub const DEFAULT: &str = "brave";

/// The list, sorted by level and then by name.
pub const ENGINES: [Engine; 9] = [
    Engine {
        id: "duckduckgo",
        name: "DuckDuckGo",
        address: "https://duckduckgo.com/",
        parameter: "q",
        answers: [true, true, true],
        why: "By its own privacy policy, it keeps no IP address or other identifier with searches, shares nothing that ties a search to you and builds no profile of you.",
        short: "Keeps no identifier with searches; builds no profile.",
        keeps: "search words without any identifier.",
        results: "mostly Microsoft Bing for the links, with its own crawler and other sources.",
        country: "United States",
        policy: "https://duckduckgo.com/privacy",
    },
    Engine {
        id: "mojeek",
        name: "Mojeek",
        address: "https://www.mojeek.com/search",
        parameter: "q",
        answers: [true, true, true],
        why: "By its own privacy policy, it records no IP address, sends no identifier to anyone and makes no profile.",
        short: "Records no IP address and makes no profile.",
        keeps: "the search words, without your IP address, in logs for 90 days; words that were searched at least 20 times stay longer, in statistics; the words and your country also go to advertising partners.",
        results: "its own index.",
        country: "United Kingdom",
        policy: "https://www.mojeek.com/about/privacy/",
    },
    Engine {
        id: "startpage",
        name: "Startpage",
        address: "https://www.startpage.com/sp/search",
        parameter: "query",
        answers: [true, true, true],
        why: "By its own privacy policy, it takes your IP address off a search before it passes it on, logs no searches and makes no profile.",
        short: "Takes your IP address off searches and logs none.",
        keeps: "no searches and no IP address, except the address of an automated program that sends too many searches, which it blocks and keeps.",
        results: "Google and Microsoft Bing.",
        country: "Netherlands",
        policy: "https://www.startpage.com/en/privacy-policy",
    },
    Engine {
        id: "brave",
        name: "Brave Search",
        address: "https://search.brave.com/search",
        parameter: "q",
        answers: [true, false, true],
        why: "By its own privacy policy and help pages, it keeps nothing that links a search to you and builds no profile of you, but it sends some shopping searches to Amazon with a shortened IP address.",
        short: "No profile; some shopping searches also go to Amazon.",
        keeps: "the words of searches with the device type, country, language and date; IP addresses only for seconds, against bots; questions to its AI answers go to another company, without your IP address.",
        results: "its own index.",
        country: "United States",
        policy: "https://search.brave.com/help/privacy-policy",
    },
    Engine {
        id: "ecosia",
        name: "Ecosia",
        address: "https://www.ecosia.org/search",
        parameter: "q",
        answers: [false, false, true],
        why: "By its own privacy policy, it makes no personal profile of you, but it keeps your IP address for a time and sends it with your search to Microsoft Bing or Google.",
        short: "No profile, but keeps your IP address and passes it on.",
        keeps: "your IP address for up to 7 days; for how long its search partners keep it, it refers to their own policies.",
        results: "Microsoft Bing, Google and an index it builds with Qwant.",
        country: "Germany",
        policy: "https://www.ecosia.org/privacy",
    },
    Engine {
        id: "qwant",
        name: "Qwant",
        address: "https://www.qwant.com/",
        parameter: "q",
        answers: [false, false, true],
        why: "By its own privacy policy, it makes no advertising profile without your consent, but it keeps a scrambled form of your IP address and sends part of the address, and for security sometimes all of it, to Microsoft.",
        short: "No ad profile unless you agree; your IP can go to Microsoft.",
        keeps: "a scrambled form of your IP address with details of your search, for statistics, for 25 months.",
        results: "its own, and Microsoft Bing where it has none.",
        country: "France",
        policy: "https://help.qwant.com/hc/en-us/articles/51727570783761-Privacy-policy",
    },
    Engine {
        id: "yahoo",
        name: "Yahoo",
        address: "https://search.yahoo.com/search",
        parameter: "p",
        answers: [false, false, true],
        why: "By its own privacy policy for Europe, it makes an advertising profile of you only with your consent, but it shares your searches and technical identifiers with its search partners.",
        short: "Profiles only with consent; shares searches with partners.",
        keeps: "your searches, for as long as it says it needs them.",
        results: "Microsoft Bing.",
        country: "Ireland",
        policy: "https://legal.yahoo.com/ie/en/yahoo/privacy/index.html",
    },
    Engine {
        id: "bing",
        name: "Bing",
        address: "https://www.bing.com/search",
        parameter: "q",
        answers: [false, false, false],
        why: "By its own privacy policy, it uses your searches with your IP address and cookie identifiers, and can personalise ads with what you searched for.",
        short: "Uses your searches, IP and cookies; can personalise ads.",
        keeps: "your searches with your IP address; its part about Bing names no time.",
        results: "Microsoft's own search.",
        country: "United States",
        policy: "https://www.microsoft.com/en-us/privacy/privacystatement",
    },
    Engine {
        id: "google",
        name: "Google",
        address: "https://www.google.com/search",
        parameter: "q",
        answers: [false, false, false],
        why: "By its own privacy policy, it can show you ads based on your interests and activity, searches among them, depending on your settings.",
        short: "Can show ads based on your searches and activity.",
        keeps: "your searches and IP address; in its logs of advertising data, part of the address is removed after 9 months.",
        results: "Google's own search.",
        country: "United States",
        policy: "https://policies.google.com/privacy",
    },
];

/// The engine of this value of the setting, if there is one.
pub fn find(id: &str) -> Option<&'static Engine> {
    ENGINES.iter().find(|engine| engine.id == id)
}

/// The engine to search with for this value of the setting: Brave Search for a value that names none.
pub fn engine(id: &str) -> &'static Engine {
    find(id)
        .or_else(|| find(DEFAULT))
        .expect("the default engine is in the list")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_is_sorted_by_level_and_then_by_name() {
        let listed: Vec<(Level, &str)> = ENGINES.iter().map(|e| (e.level(), e.name)).collect();
        assert_eq!(
            listed,
            [
                (Level::High, "DuckDuckGo"),
                (Level::High, "Mojeek"),
                (Level::High, "Startpage"),
                (Level::Medium, "Brave Search"),
                (Level::Medium, "Ecosia"),
                (Level::Medium, "Qwant"),
                (Level::Medium, "Yahoo"),
                (Level::Low, "Bing"),
                (Level::Low, "Google"),
            ]
        );
    }

    #[test]
    fn the_level_follows_from_the_three_answers() {
        let with = |answers| Engine {
            answers,
            ..*engine(DEFAULT)
        };
        for first in [false, true] {
            for second in [false, true] {
                let expected = if first && second {
                    Level::High
                } else {
                    Level::Medium
                };
                assert_eq!(with([first, second, true]).level(), expected);
                assert_eq!(with([first, second, false]).level(), Level::Low);
            }
        }
    }

    /// The default is named in one place, [`DEFAULT`].
    #[test]
    fn the_default_engine_is_brave_search() {
        assert_eq!(DEFAULT, "brave");
    }

    #[test]
    fn an_unknown_value_gives_brave_search() {
        for value in ["", "x", "Brave", "GOOGLE"] {
            assert_eq!(engine(value).id, "brave", "{value:?}");
        }
        assert_eq!(engine("mojeek").name, "Mojeek");
    }

    #[test]
    fn a_search_carries_the_words_and_nothing_else() {
        for (id, address) in [
            ("brave", "https://search.brave.com/search?q=a+b%26c"),
            ("duckduckgo", "https://duckduckgo.com/?q=a+b%26c"),
            ("mojeek", "https://www.mojeek.com/search?q=a+b%26c"),
            (
                "startpage",
                "https://www.startpage.com/sp/search?query=a+b%26c",
            ),
            ("ecosia", "https://www.ecosia.org/search?q=a+b%26c"),
            ("qwant", "https://www.qwant.com/?q=a+b%26c"),
            ("bing", "https://www.bing.com/search?q=a+b%26c"),
            ("google", "https://www.google.com/search?q=a+b%26c"),
            ("yahoo", "https://search.yahoo.com/search?p=a+b%26c"),
        ] {
            assert_eq!(engine(id).search_address("a b&c").as_str(), address);
        }
    }

    #[test]
    fn the_line_over_the_list_carries_the_day_of_reading() {
        assert!(SHORT_SOURCE.contains(READ_ON));
    }

    #[test]
    fn every_engine_says_where_its_sentence_comes_from() {
        let page = include_str!("../../../docs/design/ux/search-engines.md");
        for engine in &ENGINES {
            assert!(engine.why.starts_with("By its own privacy policy"));
            assert!(engine.policy.starts_with("https://"));
            assert!(page.contains(engine.policy), "{}", engine.name);
            assert!(page.contains(engine.why), "{}", engine.name);
            assert!(page.contains(engine.short), "{}", engine.name);
            assert!(engine.short.chars().count() <= 60, "{}", engine.name);
        }
    }
}
