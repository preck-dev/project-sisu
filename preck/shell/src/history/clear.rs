// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The form that clears browsing data (rules CL1 to CL5 of `docs/design/ux/history.md`): a time
//! range, a box for each kind of data, none ticked. Plain data; the history page holds one while
//! the form is open ([`super::page::Page::form`]), and what it asks for leaves the page as a
//! [`Request`] that the window carries out with the engine.

use crate::strings::history as words;

/// The time that is cleared (rule CL1).
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Range {
    LastHour,
    Last24Hours,
    Last7Days,
    Last4Weeks,
    Everything,
}

impl Range {
    pub const ALL: [Range; 5] = [
        Range::LastHour,
        Range::Last24Hours,
        Range::Last7Days,
        Range::Last4Weeks,
        Range::Everything,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Range::LastHour => words::RANGE_HOUR,
            Range::Last24Hours => words::RANGE_DAY,
            Range::Last7Days => words::RANGE_WEEK,
            Range::Last4Weeks => words::RANGE_MONTH,
            Range::Everything => words::RANGE_ALL,
        }
    }

    /// How far back it reaches, in seconds; none for everything.
    pub fn seconds(self) -> Option<u64> {
        match self {
            Range::LastHour => Some(60 * 60),
            Range::Last24Hours => Some(24 * 60 * 60),
            Range::Last7Days => Some(7 * 24 * 60 * 60),
            Range::Last4Weeks => Some(28 * 24 * 60 * 60),
            Range::Everything => None,
        }
    }

    /// The time from which things are cleared, when it is `now`; none for everything.
    pub fn since(self, now: u64) -> Option<u64> {
        self.seconds().map(|seconds| now.saturating_sub(seconds))
    }
}

/// A kind of data that can be cleared (rule CL1).
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum Data {
    History,
    Cookies,
    Cache,
    Downloads,
    Answers,
}

impl Data {
    pub const ALL: [Data; 5] = [
        Data::History,
        Data::Cookies,
        Data::Cache,
        Data::Downloads,
        Data::Answers,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Data::History => words::DATA_HISTORY,
            Data::Cookies => words::DATA_COOKIES,
            Data::Cache => words::DATA_CACHE,
            Data::Downloads => words::DATA_DOWNLOADS,
            Data::Answers => words::DATA_ANSWERS,
        }
    }

    /// The line under the box, if it has one: what a person should know before ticking it. The
    /// engine does not say when a cookie or a cached file was made, and an answer has no date,
    /// so those are cleared for every site whatever the range (rule CL2); the list of downloads
    /// leaves the files (rule CL2).
    pub fn note(self, range: Range) -> Option<&'static str> {
        match self {
            Data::History => Some(words::PINNED_SITES_STAY),
            Data::Downloads => Some(words::FILES_STAY),
            Data::Cookies | Data::Cache | Data::Answers => {
                (range != Range::Everything).then_some(words::WHATEVER_THE_TIME)
            },
        }
    }

    /// Whether pages that are open could be holding what was cleared (rule CL4).
    pub fn held_by_pages(self) -> bool {
        matches!(self, Data::Cookies | Data::Cache)
    }
}

/// The form while it is open.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Form {
    pub range: Range,
    ticked: Vec<Data>,
}

impl Default for Form {
    /// Last hour, as Chrome opens its dialog, and no box ticked (rule CL1).
    fn default() -> Form {
        Form {
            range: Range::LastHour,
            ticked: Vec::new(),
        }
    }
}

impl Form {
    pub fn is_ticked(&self, data: Data) -> bool {
        self.ticked.contains(&data)
    }

    pub fn toggle(&mut self, data: Data) {
        match self.ticked.iter().position(|d| *d == data) {
            Some(at) => {
                self.ticked.remove(at);
            },
            None => self.ticked.push(data),
        }
    }

    /// What is ticked, in the order of the boxes.
    pub fn chosen(&self) -> Vec<Data> {
        let mut chosen = self.ticked.clone();
        chosen.sort();
        chosen
    }
}

/// What the form asked for, as the window carries it out (rule CL2).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Request {
    pub range: Range,
    /// The time from which things go, in seconds since 1 January 1970; none is everything.
    pub since: Option<u64>,
    pub data: Vec<Data>,
}

impl Request {
    pub fn has(&self, data: Data) -> bool {
        self.data.contains(&data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_five_times_reach_back_as_far_as_they_say() {
        let now = 1_800_000_000;
        assert_eq!(Range::LastHour.since(now), Some(now - 3600));
        assert_eq!(Range::Last24Hours.since(now), Some(now - 86_400));
        assert_eq!(Range::Last7Days.since(now), Some(now - 7 * 86_400));
        assert_eq!(Range::Last4Weeks.since(now), Some(now - 28 * 86_400));
        assert_eq!(Range::Everything.since(now), None);
        assert_eq!(Range::LastHour.since(10), Some(0));
    }

    #[test]
    fn a_form_starts_with_the_last_hour_and_no_box_ticked() {
        let form = Form::default();
        assert_eq!(form.range, Range::LastHour);
        assert!(form.chosen().is_empty());
    }

    #[test]
    fn boxes_are_ticked_and_unticked_and_come_out_in_their_order() {
        let mut form = Form::default();
        form.toggle(Data::Answers);
        form.toggle(Data::History);
        form.toggle(Data::Cache);
        form.toggle(Data::Cache);
        assert_eq!(form.chosen(), [Data::History, Data::Answers]);
        assert!(form.is_ticked(Data::Answers));
        assert!(!form.is_ticked(Data::Cache));
    }

    #[test]
    fn what_has_no_time_says_so_unless_everything_is_chosen() {
        for data in [Data::Cookies, Data::Cache, Data::Answers] {
            assert!(data.note(Range::LastHour).is_some(), "{data:?}");
            assert!(data.note(Range::Everything).is_none(), "{data:?}");
        }
        assert_eq!(
            Data::History.note(Range::Everything),
            Some(words::PINNED_SITES_STAY)
        );
        assert!(Data::Downloads.note(Range::Everything).is_some());
    }
}
