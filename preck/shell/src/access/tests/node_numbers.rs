// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The nodes that are numbered from a base: no two ranges of numbers may meet, or one node of the
//! tree stands for two things (issue #2706). A new base gets a line here.

use super::*;

#[test]
fn no_two_ranges_of_node_numbers_meet() {
    // The first number of each range, and how many numbers are its own.
    let mut ranges = [
        ("the tabs", TAB_FIRST, 900),
        ("the address text", ADDRESS_TEXT, 2_000),
        ("the panel's controls", PANEL_CONTROL, 100),
        ("the panel's sites", PANEL_SITE, 1_900),
        ("the panel's other nodes", PANEL_OTHER, 15_000),
        ("the settings", SETTINGS_FIRST, 30_000),
        ("the bookmarks", BOOKMARKS_FIRST, 10_000),
        ("the suggestions", SUGGESTION_FIRST, 10_000),
        ("the side bar", SIDE_NAV.0, 10_000),
        ("the tab groups", GROUP_FIRST, 10_000),
        ("the line's buttons", LINE_BUTTON, 100_000),
        ("our buttons", OURS_BUTTON, 100_000),
        ("our text", OURS_TEXT, 100_000),
        ("the answers", QUESTION_ANSWER, 10_000),
        ("the question's lines", QUESTION_TEXT, 10_000),
        ("the colours of a box", MESSAGE_SWATCH, 10_000),
        ("the report's choices", REPORT_RADIO, 100_000),
        ("the report's text", REPORT_TEXT, 100_000),
        ("the download panel's rows", DOWNLOAD_PANEL_ROW, 10_000),
        ("the download panel's text", DOWNLOAD_PANEL_TEXT, 10_000),
        ("the download panel's stops", DOWNLOAD_PANEL_STOP, 10_000),
        ("the download page's rows", DOWNLOAD_PAGE_ROW, 10_000),
        ("the download page's text", DOWNLOAD_PAGE_TEXT, 10_000),
        ("the menu", MENU_STOP, 10_000),
        ("the menu of a tab", TAB_MENU_STOP, 10_000),
        ("the menu of a group", GROUP_MENU_STOP, 10_000),
        ("the download page's lists", DOWNLOAD_PAGE_LIST, 10_000),
        (
            "the download page's headings",
            DOWNLOAD_PAGE_HEADING,
            10_000,
        ),
        ("the history", HISTORY_FIRST, 100_000),
        ("the groups of a list", SELECT_GROUP, SELECT_SPAN),
        ("the options of a list", SELECT_OPTION, SELECT_SPAN),
        ("the windows of a tab's menu", TAB_MENU_WINDOW, 1 << 32),
    ];
    ranges.sort_by_key(|range| range.1);
    for pair in ranges.windows(2) {
        let [(first, start, length), (second, next, _)] = [pair[0], pair[1]];
        assert!(start + length <= next, "{first} runs into {second}");
    }
}
