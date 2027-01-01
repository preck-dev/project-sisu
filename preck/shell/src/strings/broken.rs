// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Every string of section 14 of `docs/design/ux/broken-site.md`: the line under the toolbar, the
//! pages for a load that failed, the two warnings, the report page and the report's own lines
//! (rule NV2). Each constant has the name of its row, in capitals. A word in braces, such as
//! `{host}`, is filled in with [`fill`] when the sentence is shown.
//!
//! The list [`ALL`] is the table of the document, row for row, and a test reads the document and
//! fails if the two differ in a name, a word, or what the string is. Another test fails if a
//! string holds a word that these screens do not use (rule NV1).
//!
//! The strings of the list [`OWN`] are of this window and not of section 14. The test of the
//! words reads them too.

/// What a string is, as the last column of the document's table says.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    Text,
    Button,
    Heading,
    Label,
    Status,
    /// Filled into another string.
    Word,
    /// A line of a report.
    Report,
}

/// Puts each `(name, value)` into the `{name}` of `template`. A name that the template does not
/// have is ignored, and a `{name}` that is not given is left as it is.
pub fn fill(template: &str, values: &[(&str, &str)]) -> String {
    let mut text = template.to_string();
    for (name, value) in values {
        text = text.replace(&format!("{{{name}}}"), value);
    }
    text
}

/// The line; the words are those of section 5.14 of the UX direction.
pub const LINE_VIDEO: &str = "This browser cannot play protected video yet.";

/// The line.
pub const LINE_CALLS: &str = "This browser cannot make calls yet.";

/// The line.
pub const LINE_SCREEN: &str = "This browser cannot share your screen yet.";

/// The line.
pub const LINE_PDF: &str = "This browser cannot show PDF files yet.";

/// The line, when a page sends the tab to such an address; the Enter line of the address field, when the person types one (its rule S5).
pub const LINE_SCHEME: &str = "This browser cannot open {kind} addresses.";

/// The line, for a site that the list in the browser names as refusing it.
pub const LINE_REFUSED: &str = "{site} turned this browser away when this version was made.";

/// The same, once the list says that the site has been written to.
pub const LINE_REFUSED_ASKED: &str = "{site} turned this browser away when this version was made. Its owners have been asked to stop.";

/// Button, on the line for a kind of address only.
pub const LINE_COPY: &str = "Copy the address";

/// Said, and shown in the line, after that button is pressed.
pub const LINE_COPIED: &str = "Copied.";

/// Button, on every line.
pub const LINE_CLOSE: &str = "Close";

/// That button's name for assistive tools, and its tooltip.
pub const LINE_CLOSE_NAME: &str = "Close this message";

/// The reload button while a page loads: its name and tooltip.
pub const LOAD_STOP: &str = "Stop";

/// Said once to a screen reader when a load starts.
pub const LOAD_STATUS: &str = "Loading {host}";

/// Said once when it ends.
pub const LOAD_DONE: &str = "Page loaded";

/// Said when the person stops it.
pub const LOAD_STOPPED: &str = "Loading stopped";

/// Heading of the page for a system that cannot lock a content process down.
pub const NO_LOCKDOWN_H: &str = "Pages cannot be locked down on this system";

/// What happened.
pub const NO_LOCKDOWN_B: &str = "This browser was started with --sandbox, and this system offers neither a user namespace nor Landlock. The part that shows pages was therefore not started, and no page was loaded.";

/// What to do.
pub const NO_LOCKDOWN_T: &str = "Turn on Landlock (Linux 5.13 or newer) or allow user namespaces, then start the browser again. You can also start it without --sandbox; pages then run with no lockdown.";

/// Heading of the page for a private window that could not be opened.
pub const NO_PRIVATE_H: &str = "The private window could not be opened";

/// What happened.
pub const NO_PRIVATE_B: &str = "The system has no file left to open, so nothing was loaded.";

/// What to do.
pub const NO_PRIVATE_T: &str =
    "Close other programs or windows, close this private window, then open a new one.";

/// Heading of the page for a content process that could not be started.
pub const NO_PROCESS_H: &str = "The browser could not start the processes for pages";

/// What happened.
pub const NO_PROCESS_B: &str = "Pages are set to run in processes of their own, and one could not be started, so this page was not loaded. The fault is not the site's.";

/// What to do. The switch is in Settings on Windows only.
#[cfg(windows)]
pub const NO_PROCESS_T: &str = "In Settings, turn off \"Run pages in processes of their own\", or start the browser with --one-process; in both cases without --multiprocess and --sandbox. Close all of the browser's windows first: a window that is open keeps its mode.";

/// What to do. Elsewhere pages run in processes of their own only when an option asks for it.
#[cfg(not(windows))]
pub const NO_PROCESS_T: &str = "Close all of the browser's windows, then start it again without --multiprocess and --sandbox: a window that is open keeps its mode.";

/// The strings of the pages for a system that cannot lock a content process down, for a content
/// process that could not be started and for a private window that could not be opened, which
/// section 14 does not have.
pub const OWN: [(&str, &str, Kind); 9] = [
    ("no_process_h", NO_PROCESS_H, Kind::Heading),
    ("no_process_b", NO_PROCESS_B, Kind::Text),
    ("no_process_t", NO_PROCESS_T, Kind::Text),
    ("no_lockdown_h", NO_LOCKDOWN_H, Kind::Heading),
    ("no_lockdown_b", NO_LOCKDOWN_B, Kind::Text),
    ("no_lockdown_t", NO_LOCKDOWN_T, Kind::Text),
    ("no_private_h", NO_PRIVATE_H, Kind::Heading),
    ("no_private_b", NO_PRIVATE_B, Kind::Text),
    ("no_private_t", NO_PRIVATE_T, Kind::Text),
];

/// Heading.
pub const FAIL_NAME_H: &str = "{host} could not be found";

/// What happened.
pub const FAIL_NAME_B: &str = "The name {host} could not be looked up. It may be misspelt, or this computer may have no connection.";

/// What to try.
pub const FAIL_NAME_T: &str = "Check the address for typing mistakes, and check that this computer is connected to a network. If the site opens in another browser on this computer, report the site.";

/// Heading.
pub const FAIL_OFFLINE_H: &str = "This computer is not connected to a network";

/// What happened.
pub const FAIL_OFFLINE_B: &str = "No network was found, so nothing could be loaded.";

/// What to try.
pub const FAIL_OFFLINE_T: &str = "Connect to a network, then try again.";

/// Heading.
pub const FAIL_CONNECT_H: &str = "{host} did not answer";

/// What happened.
pub const FAIL_CONNECT_B: &str = "This browser asked {host} for the page and got no answer. The site may be down, or something on the network may be in the way.";

/// What to try.
pub const FAIL_CONNECT_T: &str = "Try again in a little while. If the site opens in another browser on this computer, report the site.";

/// Heading.
pub const FAIL_CUT_H: &str = "The connection to {host} broke off";

/// What happened.
pub const FAIL_CUT_B: &str = "The connection ended before the page had arrived.";

/// What to try.
pub const FAIL_CUT_T: &str =
    "Try again. If it keeps happening here and not in another browser, report the site.";

/// Heading.
pub const FAIL_REDIRECT_H: &str = "{host} kept sending this browser elsewhere";

/// What happened.
pub const FAIL_REDIRECT_B: &str = "The site answered each request by pointing to another address, and never with a page. That is usually a fault of the site.";

/// What to try.
pub const FAIL_REDIRECT_T: &str =
    "Try again later. If it keeps happening here and not in another browser, report the site.";

/// Heading.
pub const FAIL_UNREADABLE_H: &str = "The answer from {host} could not be read";

/// What happened.
pub const FAIL_UNREADABLE_B: &str = "The site answered, but not in a form that this browser understands. The fault may be this browser's.";

/// What to try.
pub const FAIL_UNREADABLE_T: &str = "If the page opens in another browser, report the site.";

/// Heading.
pub const FAIL_HANDSHAKE_H: &str = "The connection to {host} was cut off";

/// What happened.
pub const FAIL_HANDSHAKE_B: &str = "The connection was cut off while encryption was being set up.";

/// What to try.
pub const FAIL_HANDSHAKE_T: &str =
    "Try again. If it keeps happening here and not in another browser, report the site.";

/// Heading.
pub const FAIL_EMPTY_H: &str = "{host} answered with an error and no page";

/// What happened, for a number with no row in section 5.3.
pub const FAIL_EMPTY_B: &str =
    "The site's answer was the number {status}, and it sent nothing to show.";

/// What happened, for a number that has a row there.
pub const FAIL_EMPTY_B_MEANS: &str = "The site's answer was the number {status}, which means {meaning}, and it sent nothing to show.";

/// What to try.
pub const FAIL_EMPTY_T: &str = "Check the address. If the page opens in another browser, report the site: some sites turn away browsers they do not know.";

/// Heading.
pub const FAIL_PORT_H: &str = "This address cannot be opened";

/// What happened.
pub const FAIL_PORT_B: &str = "The address has :{port} after the name of the site. That is a port number which browsers do not connect to, because it is used for other things than web pages.";

/// What to try.
pub const FAIL_PORT_T: &str = "Check the address.";

/// Heading.
pub const FAIL_FILE_H: &str = "This file could not be opened";

/// What happened.
pub const FAIL_FILE_B: &str =
    "There is no file with this name in this folder, or this browser is not allowed to read it.";

/// What to try.
pub const FAIL_FILE_T: &str = "Check the name of the file and of the folder.";

/// Heading.
pub const FAIL_CRASH_H: &str = "This page stopped working";

/// What happened.
pub const FAIL_CRASH_B: &str =
    "The part of the browser that was showing this page has stopped. The fault is this browser's.";

/// What to try.
pub const FAIL_CRASH_T: &str = "Try again. If it happens again on this page, report the site.";

/// Heading.
pub const FAIL_UNKNOWN_H: &str = "This page could not be loaded";

/// What happened.
pub const FAIL_UNKNOWN_B: &str = "This browser could not tell why.";

/// What to try.
pub const FAIL_UNKNOWN_T: &str = "Check the address, and check that this computer is connected to a network. Then try again. If it keeps happening here and not in another browser, report the site.";

/// The meaning of 403.
pub const MEAN_403: &str = "that the site will not show this page to this browser or to you";

/// The meaning of 404.
pub const MEAN_404: &str = "that there is no page at this address";

/// The meaning of 410.
pub const MEAN_410: &str = "that the page has been taken away";

/// The meaning of 429.
pub const MEAN_429: &str = "that the site was asked too often";

/// The meaning of 500 to 599.
pub const MEAN_5XX: &str = "that something went wrong on the site's side";

/// Button, on a page that could not be loaded and on both warnings.
pub const FAIL_TRY: &str = "Try again";

/// Button, on nine of the pages that could not be loaded, under "More" on the certificate warning and on the page that asks; it opens the report in a new tab and sends nothing.
pub const FAIL_REPORT: &str = "Report this site";

/// Button that opens and closes the engine's own words.
pub const FAIL_DETAILS: &str = "Details";

/// Above those words, behind "Details" and under "More".
pub const FAIL_DETAILS_NOTE: &str = "What the browser's engine reported, in its own words:";

/// Heading.
pub const CERT_H: &str = "This browser could not check that this is really {host}";

/// What happened.
pub const CERT_B: &str = "A site proves who it is with a certificate. The one that arrived could not be checked, so this may be another computer standing in for {host}, or the site may be set up wrongly.";

/// The reason, when the dates are the fault.
pub const CERT_DATES: &str = "Its certificate is not valid today: it runs from {from} to {until}. This computer's clock says that today is {today}. If that is wrong, set the clock and try again.";

/// The reason, when the name is the fault.
pub const CERT_NAME: &str = "Its certificate was issued for another name: {names}.";

/// The reason, for a certificate that a site made for itself.
pub const CERT_SELF: &str =
    "Its certificate was issued by the site itself, so nobody vouches for it.";

/// The reason, when the issuer is the fault.
pub const CERT_ISSUER: &str =
    "Its certificate was issued by someone this computer does not know: {issuer}.";

/// The reason, when the engine gives no kind.
pub const CERT_OTHER: &str = "Its certificate was refused.";

/// Under the reason.
pub const CERT_NOTHING: &str = "Nothing of yours has been sent to it.";

/// Button, the first and the one with focus; on both warnings.
pub const CERT_BACK: &str = "Go back";

/// Button that opens and closes the rest.
pub const CERT_MORE: &str = "More";

/// Under "More".
pub const CERT_DETAILS: &str =
    "The certificate that arrived: issued to {names}, by {issuer}, valid from {from} to {until}.";

/// Under "More", above "Report this site".
pub const CERT_REPORT: &str =
    "If {host} opens without a warning in another browser on this computer, report the site.";

/// Button, the last under "More", when going on is offered.
pub const CERT_GO: &str = "Open {host} anyway";

/// Above that button.
pub const CERT_GO_NOTE: &str = "If you go on, this browser accepts this certificate for {host} {until}. Whoever is standing in for the site could read and change what you send and receive, passwords included.";

/// Under "More", in place of that button, when going on is not offered.
pub const CERT_HSTS: &str = "{host} has told browsers never to open it without a certificate that can be checked, so there is no way past this page.";

/// How long a choice holds, in an ordinary window.
pub const UNTIL_BROWSER: &str = "until you close the browser";

/// The same, in a private window.
pub const UNTIL_PRIVATE: &str = "until the last private window is closed";

/// Heading.
pub const HTTP_H: &str = "{host} could not be reached with encryption";

/// What happened, when nothing answered.
pub const HTTP_B_NONE: &str = "This browser asked for https://{host} and got no answer. The site may have no encryption, or someone on the network may be blocking it.";

/// What happened, when a certificate arrived and could not be checked.
pub const HTTP_B_CERT: &str = "This browser asked for https://{host}, and the certificate that arrived could not be checked. The site may have no working encryption, or someone on the network may be standing in for it.";

/// What happened, when the connection was cut off while encryption was being set up.
pub const HTTP_B_CUT: &str = "This browser asked for https://{host}, and the connection was cut off while encryption was being set up. Someone on the network may be blocking it.";

/// Why the person is asked, after a name typed without a scheme.
pub const HTTP_WHY_TYPED: &str =
    "You typed no http:// or https://, so this browser tried encryption first.";

/// Why, where `connections.https_only` is on and the address began with http:.
pub const HTTP_WHY_SETTING: &str =
    "You are asked because this browser is set to try encryption first.";

/// What going on means.
pub const HTTP_RISK: &str = "Without encryption, anyone on the network between you and this site can read and change what you send and receive.";

/// Button, the third.
pub const HTTP_GO: &str = "Open http://{host} without encryption";

/// The last sentence above the buttons.
pub const HTTP_HOLDS: &str =
    "If you open it, this browser goes on opening {host} without encryption {until}.";

/// Above "Report this site".
pub const HTTP_REPORT: &str =
    "If https://{host} opens in another browser on this computer, report the site.";

/// Heading of the report page, for a site.
pub const REP_TITLE_SITE: &str = "Report a site that does not work";

/// Heading, when it is opened from About or by its address.
pub const REP_TITLE_BROWSER: &str = "Report a problem with this browser";

/// First sentence.
pub const REP_INTRO: &str = "Nothing on this page is sent anywhere. You make the report here, copy it, and post it yourself in a public form.";

/// Under the first sentence, when the list in the browser names the site.
pub const REP_KNOWN: &str = "{site} is already on the public list of sites that do not work yet. You need not report it again.";

/// Under the first sentence, when the report was opened from a private window.
pub const REP_PRIVATE_WINDOW: &str =
    "You opened this from a private window. A report names the site you had open there.";

/// Label of the group of choices.
pub const REP_PROBLEM: &str = "What goes wrong?";

/// Choice, for a site.
pub const REP_P_BLANK: &str = "The page stays blank or does not load";

/// Choice, for a site.
pub const REP_P_LOOKS: &str = "Part of the page is missing or looks wrong";

/// Choice, for a site.
pub const REP_P_DEAD: &str = "Buttons, forms or menus do not respond";

/// Choice, for a site.
pub const REP_P_MEDIA: &str = "Video or sound does not play";

/// Choice, for a site.
pub const REP_P_SIGNIN: &str = "I cannot sign in";

/// Choice, for a site.
pub const REP_P_REFUSED: &str = "The site says that this browser is not supported";

/// Choice, for a site.
pub const REP_P_SLOW: &str = "The page is very slow";

/// Choice, in both kinds of report.
pub const REP_P_OTHER: &str = "Something else";

/// Choice, for the browser.
pub const REP_B_CLOSED: &str = "The browser closed by itself or stopped responding";

/// Choice, for the browser.
pub const REP_B_LOOKS: &str =
    "Something in the browser's own windows looks wrong or does not respond";

/// Choice, for the browser.
pub const REP_B_SETTING: &str = "A setting does not do what its sentence says";

/// Label of the text field.
pub const REP_DESCRIBE: &str = "Describe it, if you like";

/// Under the text field.
pub const REP_DESCRIBE_NOTE: &str =
    "Leave out passwords, names and anything else that is private: the form is public.";

/// Label of the group of ticks.
pub const REP_ADD: &str = "Add to the report";

/// Tick.
pub const REP_T_PAGE: &str =
    "The address of the page: its path stays, and what follows a ? or a # is left out";

/// Tick, shown when something was blocked.
pub const REP_T_BLOCKED: &str =
    "The addresses that were blocked on this page, each without what follows a ? or a #";

/// Tick, shown when the blocker has lists in use.
pub const REP_T_LISTS: &str = "The date of the blocker's lists in use";

/// Tick, shown when there is such a thing.
pub const REP_T_ASKED: &str = "What this page asked for and did not get";

/// Tick, shown when the engine reported something.
pub const REP_T_ENGINE: &str = "What the browser's engine reported, in its own words, with what follows a ? or a # left out of each address";

/// Label of the report's text.
pub const REP_TEXT: &str = "The report, in full";

/// Under the report's text.
pub const REP_TEXT_NOTE: &str =
    "This is everything. Nothing is added when you copy it, and this browser keeps no copy.";

/// Button.
pub const REP_COPY: &str = "Copy the report";

/// Said, and shown beside the button, after it is pressed.
pub const REP_COPIED: &str = "Copied. Nothing was sent.";

/// Button.
pub const REP_FORM: &str = "Open the public form";

/// Above that button.
pub const REP_FORM_NOTE: &str = "This opens a page of {form_host} in a new tab, and sends it nothing of the report. To post there you need an account with it. What you post can be read by everyone, under your account's name.";

/// Button, in a report about a site.
pub const REP_LIST: &str = "Open the public list of sites";

/// Above that button.
pub const REP_LIST_NOTE: &str = "The sites that are known not to work yet, and why. Opening it loads a page of {form_host} in a new tab.";

/// In a report about the browser.
pub const REP_SECURITY: &str = "If you have found a security problem, do not post it in the public form, where everyone can read it. Report it in the private form. That form is another page of {form_host}: it opens in a new tab, and it needs an account with it too.";

/// Button under that sentence.
pub const REP_PRIVATE: &str = "Open the private form";

/// First line of a report about a site.
pub const RT_HEAD_SITE: &str = "A site does not work";

/// First line of a report about the browser.
pub const RT_HEAD_BROWSER: &str = "A problem with the browser";

/// Line of the report.
pub const RT_SITE: &str = "Site: {host}";

/// Line of the report.
pub const RT_PROBLEM: &str = "Problem: {problem}";

/// The same, when no choice was made.
pub const RT_PROBLEM_NONE: &str = "Problem: not said";

/// Line of the report, when something was written.
pub const RT_DESCRIPTION: &str = "Description: {description}";

/// Line of the report, when a line of section 4, a page of ours or a warning was on screen in that tab.
pub const RT_SHOWN: &str = "The browser showed: {sentence}";

/// Line of the report.
pub const RT_BROWSER: &str = "Browser: version {version}, {platform}";

/// Line of the report.
pub const RT_PROTECTION: &str = "Protection: {mode}; cookies of embedded sites {cookies}; pages without encryption {http}; site data at close {close}";

/// Line of the report.
pub const RT_BLOCKING: &str = "Blocking on this site: {blocking}";

/// Line of the report, when ticked.
pub const RT_PAGE: &str = "Page: {address}";

/// Line of the report, when ticked; the addresses follow, one to a line.
pub const RT_BLOCKED: &str = "Blocked on this page: {count}";

/// Line of the report, when ticked.
pub const RT_LISTS: &str = "Blocker's lists: of {date}";

/// Line of the report, when ticked.
pub const RT_ASKED: &str = "Asked for and not got: {kinds}";

/// Line of the report, when ticked.
pub const RT_ENGINE: &str = "The engine reported: {text}";

/// In the line about protection, for `cookies.third_party` at `partitioned`.
pub const RW_COOKIES_APART: &str = "kept apart";

/// The same, at `blocked`.
pub const RW_COOKIES_BLOCKED: &str = "blocked";

/// The same, where they are allowed, everywhere or for this site.
pub const RW_COOKIES_ALLOWED: &str = "allowed";

/// In the same line, for `connections.https_only` off.
pub const RW_HTTP_OPENED: &str = "opened";

/// The same, on.
pub const RW_HTTP_ASKED: &str = "asked about";

/// In the same line, for `site_data.clear_on_close` off.
pub const RW_CLOSE_KEPT: &str = "kept";

/// The same, on.
pub const RW_CLOSE_DELETED: &str = "deleted";

/// In the line about blocking.
pub const RW_BLOCK_ON: &str = "on";

/// The same, where the person turned it off for the site.
pub const RW_BLOCK_OFF_SITE: &str = "off for this site";

/// The same, where it is turned off in Settings.
pub const RW_BLOCK_OFF_ALL: &str = "off for all sites";

/// The same, where the blocker's lists could not be loaded.
pub const RW_BLOCK_BROKEN: &str = "not working";

/// In the line about what was blocked.
pub const RW_REQUESTS_ONE: &str = "1 request";

/// The same, for more than one.
pub const RW_REQUESTS: &str = "{n} requests";

/// Last line of the blocked addresses, beyond 200; the site button's words.
pub const RW_MORE: &str = "and {n} more that are not listed";

/// In the place of an address that the browser cannot take apart.
pub const RW_UNREADABLE: &str = "(an address that could not be read)";

/// Every string, in the order of the document's table.
pub const ALL: [(&str, &str, Kind); 153] = [
    ("line_video", LINE_VIDEO, Kind::Text),
    ("line_calls", LINE_CALLS, Kind::Text),
    ("line_screen", LINE_SCREEN, Kind::Text),
    ("line_pdf", LINE_PDF, Kind::Text),
    ("line_scheme", LINE_SCHEME, Kind::Text),
    ("line_refused", LINE_REFUSED, Kind::Text),
    ("line_refused_asked", LINE_REFUSED_ASKED, Kind::Text),
    ("line_copy", LINE_COPY, Kind::Button),
    ("line_copied", LINE_COPIED, Kind::Status),
    ("line_close", LINE_CLOSE, Kind::Button),
    ("line_close_name", LINE_CLOSE_NAME, Kind::Label),
    ("load_stop", LOAD_STOP, Kind::Button),
    ("load_status", LOAD_STATUS, Kind::Status),
    ("load_done", LOAD_DONE, Kind::Status),
    ("load_stopped", LOAD_STOPPED, Kind::Status),
    ("fail_name_h", FAIL_NAME_H, Kind::Heading),
    ("fail_name_b", FAIL_NAME_B, Kind::Text),
    ("fail_name_t", FAIL_NAME_T, Kind::Text),
    ("fail_offline_h", FAIL_OFFLINE_H, Kind::Heading),
    ("fail_offline_b", FAIL_OFFLINE_B, Kind::Text),
    ("fail_offline_t", FAIL_OFFLINE_T, Kind::Text),
    ("fail_connect_h", FAIL_CONNECT_H, Kind::Heading),
    ("fail_connect_b", FAIL_CONNECT_B, Kind::Text),
    ("fail_connect_t", FAIL_CONNECT_T, Kind::Text),
    ("fail_cut_h", FAIL_CUT_H, Kind::Heading),
    ("fail_cut_b", FAIL_CUT_B, Kind::Text),
    ("fail_cut_t", FAIL_CUT_T, Kind::Text),
    ("fail_handshake_h", FAIL_HANDSHAKE_H, Kind::Heading),
    ("fail_handshake_b", FAIL_HANDSHAKE_B, Kind::Text),
    ("fail_handshake_t", FAIL_HANDSHAKE_T, Kind::Text),
    ("fail_redirect_h", FAIL_REDIRECT_H, Kind::Heading),
    ("fail_redirect_b", FAIL_REDIRECT_B, Kind::Text),
    ("fail_redirect_t", FAIL_REDIRECT_T, Kind::Text),
    ("fail_unreadable_h", FAIL_UNREADABLE_H, Kind::Heading),
    ("fail_unreadable_b", FAIL_UNREADABLE_B, Kind::Text),
    ("fail_unreadable_t", FAIL_UNREADABLE_T, Kind::Text),
    ("fail_empty_h", FAIL_EMPTY_H, Kind::Heading),
    ("fail_empty_b", FAIL_EMPTY_B, Kind::Text),
    ("fail_empty_b_means", FAIL_EMPTY_B_MEANS, Kind::Text),
    ("fail_empty_t", FAIL_EMPTY_T, Kind::Text),
    ("fail_port_h", FAIL_PORT_H, Kind::Heading),
    ("fail_port_b", FAIL_PORT_B, Kind::Text),
    ("fail_port_t", FAIL_PORT_T, Kind::Text),
    ("fail_file_h", FAIL_FILE_H, Kind::Heading),
    ("fail_file_b", FAIL_FILE_B, Kind::Text),
    ("fail_file_t", FAIL_FILE_T, Kind::Text),
    ("fail_crash_h", FAIL_CRASH_H, Kind::Heading),
    ("fail_crash_b", FAIL_CRASH_B, Kind::Text),
    ("fail_crash_t", FAIL_CRASH_T, Kind::Text),
    ("fail_unknown_h", FAIL_UNKNOWN_H, Kind::Heading),
    ("fail_unknown_b", FAIL_UNKNOWN_B, Kind::Text),
    ("fail_unknown_t", FAIL_UNKNOWN_T, Kind::Text),
    ("mean_403", MEAN_403, Kind::Word),
    ("mean_404", MEAN_404, Kind::Word),
    ("mean_410", MEAN_410, Kind::Word),
    ("mean_429", MEAN_429, Kind::Word),
    ("mean_5xx", MEAN_5XX, Kind::Word),
    ("fail_try", FAIL_TRY, Kind::Button),
    ("fail_report", FAIL_REPORT, Kind::Button),
    ("fail_details", FAIL_DETAILS, Kind::Button),
    ("fail_details_note", FAIL_DETAILS_NOTE, Kind::Text),
    ("cert_h", CERT_H, Kind::Heading),
    ("cert_b", CERT_B, Kind::Text),
    ("cert_dates", CERT_DATES, Kind::Text),
    ("cert_name", CERT_NAME, Kind::Text),
    ("cert_self", CERT_SELF, Kind::Text),
    ("cert_issuer", CERT_ISSUER, Kind::Text),
    ("cert_other", CERT_OTHER, Kind::Text),
    ("cert_nothing", CERT_NOTHING, Kind::Text),
    ("cert_back", CERT_BACK, Kind::Button),
    ("cert_more", CERT_MORE, Kind::Button),
    ("cert_details", CERT_DETAILS, Kind::Text),
    ("cert_report", CERT_REPORT, Kind::Text),
    ("cert_go", CERT_GO, Kind::Button),
    ("cert_go_note", CERT_GO_NOTE, Kind::Text),
    ("cert_hsts", CERT_HSTS, Kind::Text),
    ("until_browser", UNTIL_BROWSER, Kind::Word),
    ("until_private", UNTIL_PRIVATE, Kind::Word),
    ("http_h", HTTP_H, Kind::Heading),
    ("http_b_none", HTTP_B_NONE, Kind::Text),
    ("http_b_cert", HTTP_B_CERT, Kind::Text),
    ("http_b_cut", HTTP_B_CUT, Kind::Text),
    ("http_why_typed", HTTP_WHY_TYPED, Kind::Text),
    ("http_why_setting", HTTP_WHY_SETTING, Kind::Text),
    ("http_risk", HTTP_RISK, Kind::Text),
    ("http_go", HTTP_GO, Kind::Button),
    ("http_holds", HTTP_HOLDS, Kind::Text),
    ("http_report", HTTP_REPORT, Kind::Text),
    ("rep_title_site", REP_TITLE_SITE, Kind::Heading),
    ("rep_title_browser", REP_TITLE_BROWSER, Kind::Heading),
    ("rep_intro", REP_INTRO, Kind::Text),
    ("rep_known", REP_KNOWN, Kind::Text),
    ("rep_private_window", REP_PRIVATE_WINDOW, Kind::Text),
    ("rep_problem", REP_PROBLEM, Kind::Label),
    ("rep_p_blank", REP_P_BLANK, Kind::Label),
    ("rep_p_looks", REP_P_LOOKS, Kind::Label),
    ("rep_p_dead", REP_P_DEAD, Kind::Label),
    ("rep_p_media", REP_P_MEDIA, Kind::Label),
    ("rep_p_signin", REP_P_SIGNIN, Kind::Label),
    ("rep_p_refused", REP_P_REFUSED, Kind::Label),
    ("rep_p_slow", REP_P_SLOW, Kind::Label),
    ("rep_p_other", REP_P_OTHER, Kind::Label),
    ("rep_b_closed", REP_B_CLOSED, Kind::Label),
    ("rep_b_looks", REP_B_LOOKS, Kind::Label),
    ("rep_b_setting", REP_B_SETTING, Kind::Label),
    ("rep_describe", REP_DESCRIBE, Kind::Label),
    ("rep_describe_note", REP_DESCRIBE_NOTE, Kind::Text),
    ("rep_add", REP_ADD, Kind::Label),
    ("rep_t_page", REP_T_PAGE, Kind::Label),
    ("rep_t_blocked", REP_T_BLOCKED, Kind::Label),
    ("rep_t_lists", REP_T_LISTS, Kind::Label),
    ("rep_t_asked", REP_T_ASKED, Kind::Label),
    ("rep_t_engine", REP_T_ENGINE, Kind::Label),
    ("rep_text", REP_TEXT, Kind::Label),
    ("rep_text_note", REP_TEXT_NOTE, Kind::Text),
    ("rep_copy", REP_COPY, Kind::Button),
    ("rep_copied", REP_COPIED, Kind::Status),
    ("rep_form", REP_FORM, Kind::Button),
    ("rep_form_note", REP_FORM_NOTE, Kind::Text),
    ("rep_list", REP_LIST, Kind::Button),
    ("rep_list_note", REP_LIST_NOTE, Kind::Text),
    ("rep_security", REP_SECURITY, Kind::Text),
    ("rep_private", REP_PRIVATE, Kind::Button),
    ("rt_head_site", RT_HEAD_SITE, Kind::Report),
    ("rt_head_browser", RT_HEAD_BROWSER, Kind::Report),
    ("rt_site", RT_SITE, Kind::Report),
    ("rt_problem", RT_PROBLEM, Kind::Report),
    ("rt_problem_none", RT_PROBLEM_NONE, Kind::Report),
    ("rt_description", RT_DESCRIPTION, Kind::Report),
    ("rt_shown", RT_SHOWN, Kind::Report),
    ("rt_browser", RT_BROWSER, Kind::Report),
    ("rt_protection", RT_PROTECTION, Kind::Report),
    ("rt_blocking", RT_BLOCKING, Kind::Report),
    ("rt_page", RT_PAGE, Kind::Report),
    ("rt_blocked", RT_BLOCKED, Kind::Report),
    ("rt_lists", RT_LISTS, Kind::Report),
    ("rt_asked", RT_ASKED, Kind::Report),
    ("rt_engine", RT_ENGINE, Kind::Report),
    ("rw_cookies_apart", RW_COOKIES_APART, Kind::Word),
    ("rw_cookies_blocked", RW_COOKIES_BLOCKED, Kind::Word),
    ("rw_cookies_allowed", RW_COOKIES_ALLOWED, Kind::Word),
    ("rw_http_opened", RW_HTTP_OPENED, Kind::Word),
    ("rw_http_asked", RW_HTTP_ASKED, Kind::Word),
    ("rw_close_kept", RW_CLOSE_KEPT, Kind::Word),
    ("rw_close_deleted", RW_CLOSE_DELETED, Kind::Word),
    ("rw_block_on", RW_BLOCK_ON, Kind::Word),
    ("rw_block_off_site", RW_BLOCK_OFF_SITE, Kind::Word),
    ("rw_block_off_all", RW_BLOCK_OFF_ALL, Kind::Word),
    ("rw_block_broken", RW_BLOCK_BROKEN, Kind::Word),
    ("rw_requests_one", RW_REQUESTS_ONE, Kind::Word),
    ("rw_requests", RW_REQUESTS, Kind::Word),
    ("rw_more", RW_MORE, Kind::Word),
    ("rw_unreadable", RW_UNREADABLE, Kind::Word),
];

/// Three sentences of the report page that stand in the place of three of section 14 while the
/// window has one tab. Section 14 says that each of the buttons "opens a page of {form_host} in a
/// new tab", and a sentence is shipped only while it is true (NV3): with one tab, the page opens
/// in this tab, in the place of the report page, and the report is gone. Each is the sentence of
/// the document with that said. When the window has tabs they are deleted and the document's are
/// used.
pub const HERE: [(&str, &str, Kind); 3] = [
    ("rep_form_note", REP_FORM_NOTE_HERE, Kind::Text),
    ("rep_list_note", REP_LIST_NOTE_HERE, Kind::Text),
    ("rep_security", REP_SECURITY_HERE, Kind::Text),
];

/// In the place of `rep_form_note`, above "Open the public form".
pub const REP_FORM_NOTE_HERE: &str = "This opens a page of {form_host} in this tab, in the place of this page, and sends it nothing of the report. The report is gone when it opens, so copy it first. To post there you need an account with it. What you post can be read by everyone, under your account's name.";

/// In the place of `rep_list_note`, above "Open the public list of sites".
pub const REP_LIST_NOTE_HERE: &str = "The sites that are known not to work yet, and why. Opening it loads a page of {form_host} in this tab, in the place of this page, and the report is gone.";

/// In the place of `rep_security`, in a report about the browser.
pub const REP_SECURITY_HERE: &str = "If you have found a security problem, do not post it in the public form, where everyone can read it. Report it in the private form. That form is another page of {form_host}: it opens in this tab, in the place of this page, and the report is gone when it opens. It needs an account with it too.";

#[cfg(test)]
mod tests;
