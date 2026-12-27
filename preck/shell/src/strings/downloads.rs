// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The words of the downloads button, its panel and `about:downloads` (rules DL5 to DL9 of
//! `docs/design/ux/downloads.md`). A word in braces is filled in with [`fill`].

pub use super::settings::fill;

/// The address of the page of all downloads (rule DL7).
pub const ADDRESS: &str = "about:downloads";
/// The heading of the page, the name of the tab and of the panel.
pub const TITLE: &str = "Downloads";
/// The name of the button (rule DL5), and the name when some are running.
pub const BUTTON: &str = "Downloads";
pub const BUTTON_RUNNING: &str = "Downloads, {count} in progress";
pub const BUTTON_RUNNING_ONE: &str = "Downloads, 1 in progress";
pub const BUTTON_FAILED: &str = "Downloads, one did not finish";

pub const SHOW_ALL: &str = "Show all downloads";
pub const CLEAR: &str = "Clear the list";
pub const CLEAR_NOTE: &str = "The files stay where they are.";
/// The question before the last private window closes on a download (rule PV5 of
/// `docs/design/ux/windows.md`), and its two answers; the first is the default.
pub const PRIVATE_STILL_GOING: &str =
    "A file is still downloading. Closing this window cancels it.";
pub const PRIVATE_KEEP: &str = "Keep the window open";
pub const PRIVATE_CANCEL: &str = "Cancel download and close";
pub const EMPTY: &str = "Nothing has been downloaded.";
pub const NONE_LEFT: &str = "The list is empty.";
pub const LIST_NAME: &str = "Downloads";
/// The sentence under the heading of the page (sketch 8).
pub const SENTENCE: &str = "Files you downloaded. Clearing the list keeps the files.";
pub const SEARCH_LABEL: &str = "Search downloads";
pub const NO_MATCH: &str = "No download matches.";
pub const OPEN_FOLDER: &str = "Open folder";
/// The headings over the rows of the page: what is still going, and a day that was not written
/// down. The other days are named as the history names them.
pub const IN_PROGRESS: &str = "In progress";
pub const EARLIER: &str = "Earlier";
/// The name of the button with three dots of a row.
pub const MORE: &str = "More for {name}";

/// How long a download still takes.
pub const LEFT_SECONDS: &str = "about {count} seconds left";
pub const LEFT_MINUTE: &str = "about 1 minute left";
pub const LEFT_MINUTES: &str = "about {count} minutes left";
pub const LEFT_HOUR: &str = "about 1 hour left";
pub const LEFT_HOURS: &str = "about {count} hours left";

pub const PAUSE: &str = "Pause";
pub const RESUME: &str = "Resume";
pub const CANCEL: &str = "Cancel";
pub const RETRY: &str = "Try again";
pub const OPEN: &str = "Open";
pub const SHOW_IN_FOLDER: &str = "Show in folder";
pub const REMOVE: &str = "Remove from the list";
pub const SAVE: &str = "Save";

/// The name of a button of a row for a screen reader: what it does, and to which file.
pub const BUTTON_OF: &str = "{action}: {name}";

pub const STATE_WAITING: &str = "Waiting for you to choose";
pub const STATE_PAUSED: &str = "Paused, {received}";
pub const STATE_PAUSED_OF: &str = "Paused, {received} of {total}";
pub const STATE_RUNNING: &str = "{received}";
pub const STATE_RUNNING_OF: &str = "{received} of {total}";
pub const STATE_FINISHED: &str = "{total}, finished";
pub const STATE_CANCELLED: &str = "Cancelled";
pub const STATE_FAILED: &str = "Failed: {why}";
pub const STATE_STOPPED: &str = "Stopped when the browser closed";
pub const FROM: &str = "From {host}";

pub const WHY_CUT: &str = "the connection was cut";
pub const WHY_STATUS: &str = "the server answered {status}";
pub const WHY_WHOLE_AGAIN: &str = "the server sent the whole file again instead of the rest";
pub const WHY_FILE: &str = "the file could not be written: {error}";
pub const WHY_CANNOT_RESUME: &str = "it cannot be resumed; start again";
pub const WHY_NOT_REPEATABLE: &str = "this download cannot be asked for again";
pub const WHY_FOLDER_GONE: &str = "the folder is gone";

/// The announcement when a download ends (read out by a screen reader).
pub const SAID_FINISHED: &str = "Download finished: {name}";
pub const SAID_FAILED: &str = "Download failed: {name}";
pub const SAID_STARTED: &str = "Download started: {name}";

/// The setting that asks where to save (rule DL3).
pub const ASK_NAME: &str = "Ask where to save each file";
pub const ASK_SAYS: &str = "Each download waits until you choose to save it.";
