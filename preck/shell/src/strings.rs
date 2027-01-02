// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Every word a person reads in the window, in one place, so that it can be translated later and
//! so that the application's name is written once.
//!
//! The command-line help and the lines the self-check prints are for the person who runs the
//! program, not for the window, and are in `cli.rs` and `check.rs`.

pub mod bookmarks;
pub mod broken;
pub mod downloads;
pub mod find;
pub mod first_run;
pub mod history;
pub mod legal;
pub mod location;
pub mod menu;
pub mod page_menu;
pub mod permission;
pub mod private;
pub mod settings;
pub mod sidebar;

/// The name of the application, as the window title and nothing else shows it.
pub const APP_NAME: &str = "Preck";

/// Why the screen stays on, as a Linux desktop may show it next to the application's name.
pub const KEEPS_SCREEN_ON: &str = "A page keeps the screen on";

/// The title of the window: the title of the page, then the application's name.
pub fn window_title(page_title: Option<&str>) -> String {
    match page_title {
        Some(title) if !title.is_empty() => format!("{title} - {APP_NAME}"),
        _ => APP_NAME.to_string(),
    }
}

pub const BACK: &str = "Back";
pub const FORWARD: &str = "Forward";
pub const RELOAD: &str = "Reload";
pub const GO: &str = "Go to the typed address";
pub const FOCUS_ADDRESS: &str = "Go to the address";
pub const CANCEL: &str = "Put back the address";
pub const NEXT_CONTROL: &str = "Go to the next control";
pub const PREVIOUS_CONTROL: &str = "Go to the previous control";
pub const SWITCH_PANE: &str = "Switch between the interface and the page";
pub const PRESS_FOCUSED: &str = "Press the button that has the keyboard";
pub const SHOW_SITE_INFORMATION: &str = "Show site information";
pub const TOGGLE_BLOCKING: &str = "Turn blocking off (or on) for this site";
pub const OPEN_SETTINGS: &str = "Settings";
pub const OPEN_DOWNLOADS: &str = "Downloads";
// The commands of the tabs (`docs/design/ux/tabs.md`). The label of the first is also the name of
// the button at the end of the row of tabs.
pub const NEW_TAB_COMMAND: &str = "Open a new tab";
pub const CLOSE_TAB_COMMAND: &str = "Close the tab";
pub const CLOSE_WINDOW_COMMAND: &str = "Close the window";
pub const NEXT_TAB_COMMAND: &str = "Go to the next tab";
pub const PREVIOUS_TAB_COMMAND: &str = "Go to the previous tab";
pub const REOPEN_TAB_COMMAND: &str = "Reopen the last closed tab";
pub const MOVE_TAB_LEFT_COMMAND: &str = "Move the tab to the left";
pub const MOVE_TAB_RIGHT_COMMAND: &str = "Move the tab to the right";
pub const GO_TO_LAST_TAB_COMMAND: &str = "Go to the last tab";
/// The name of the button that closes a tab: it is on the tab and not in the tree (the key and
/// the command close it for an assistive tool).
pub const CLOSE_TAB_BUTTON: &str = "Close tab";

// The colours of a group of tabs (`docs/design/ux/tab-groups.md`, rule GR2). A group with no name
// is called by its colour's.
pub const GROUP_BLUE: &str = "Blue";
pub const GROUP_GREEN: &str = "Green";
pub const GROUP_ORANGE: &str = "Orange";
pub const GROUP_PURPLE: &str = "Purple";
pub const GROUP_PINK: &str = "Pink";
pub const GROUP_TEAL: &str = "Teal";

/// The name of a group's label for a screen reader (rule GR13).
pub fn group_label_name(name: &str, count: usize) -> String {
    let tabs = if count == 1 { "tab" } else { "tabs" };
    format!("Tab group {name}, {count} {tabs}")
}

/// The name of a tab that is in a group (rule GR13).
pub fn tab_in_group(label: &str, group: &str) -> String {
    format!("{label}, in group {group}")
}

/// What the status says when a group was folded or opened (rule GR13).
pub fn group_folded(name: &str, folded: bool) -> String {
    let done = if folded { "folded" } else { "opened" };
    format!("Tab group {name} {done}.")
}

/// The menu of a tab (rule GR3): its name for a screen reader, and its entries.
pub const TAB_MENU: &str = "Tab menu";
pub const TAB_MENU_NEW_GROUP: &str = "Add to new group";
pub const TAB_MENU_REMOVE: &str = "Remove from group";
pub const TAB_MENU_PIN: &str = "Pin to the new tab page";
/// What the status says after it.
pub const SITE_PINNED: &str = "Pinned to the new tab page";
pub const TAB_MENU_CLOSE: &str = "Close tab";

/// The name of the drop-down list of a page's `<select>`, for a screen reader: the engine does
/// not say what the page calls it.
pub const SELECT_LIST: &str = "Choices";

/// The box of a page's `alert`, `confirm` or `prompt`: its heading, which names the site by the
/// origin of the document that asks, and its controls.
pub const MESSAGE_FROM_SITE: &str = "{site} says";
pub const MESSAGE_FROM_PAGE: &str = "This page says";
pub const MESSAGE_STOP: &str = "Stop this site from showing more messages";
pub const MESSAGE_FIELD: &str = "Your answer";
pub const MESSAGE_OK: &str = "OK";
pub const MESSAGE_CANCEL: &str = "Cancel";

/// The window's own box for a page's colour field (issue #2684).
pub const COLOUR_HEADING: &str = "Choose a colour";
pub const COLOUR_TEXT: &str = "Pick a colour, or type one as # and six digits.";
pub const COLOUR_FIELD: &str = "Colour";
pub const COLOUR_BLACK: &str = "Black";
pub const COLOUR_GREY: &str = "Grey";
pub const COLOUR_SILVER: &str = "Silver";
pub const COLOUR_WHITE: &str = "White";
pub const COLOUR_RED: &str = "Red";
pub const COLOUR_ORANGE: &str = "Orange";
pub const COLOUR_YELLOW: &str = "Yellow";
pub const COLOUR_LIME: &str = "Lime";
pub const COLOUR_GREEN: &str = "Green";
pub const COLOUR_TEAL: &str = "Teal";
pub const COLOUR_CYAN: &str = "Cyan";
pub const COLOUR_BLUE: &str = "Blue";
pub const COLOUR_NAVY: &str = "Navy";
pub const COLOUR_PURPLE: &str = "Purple";
pub const COLOUR_PINK: &str = "Pink";
pub const COLOUR_BROWN: &str = "Brown";
pub const TAB_MENU_MOVE_TO_NEW: &str = "Move to a new window";

/// "Move to window: ...", with the name of that window's shown tab.
pub fn tab_menu_move_to(shown: &str) -> String {
    format!("Move to window: {shown}")
}

pub fn tab_menu_add_to(group: &str) -> String {
    format!("Add to group \u{201c}{group}\u{201d}")
}

/// The menu of a group (rule GR4).
pub const GROUP_MENU: &str = "Group menu";
pub const GROUP_MENU_NAME: &str = "Group name";
pub const GROUP_MENU_NEW_TAB: &str = "New tab in group";
pub const GROUP_MENU_UNGROUP: &str = "Ungroup";
pub const GROUP_MENU_CLOSE: &str = "Close group";

pub fn group_ungrouped(name: &str) -> String {
    format!("Tab group {name} ungrouped.")
}

pub fn group_closed(name: &str) -> String {
    format!("Tab group {name} closed.")
}

/// What the status says when a group was made (rule GR13).
pub fn group_made(name: &str) -> String {
    format!("Tab group {name} made.")
}

/// What the status says when a group cannot fold (rule GR8).
pub const GROUP_CANNOT_FOLD: &str = "Every tab is in this group, so it cannot be folded.";

/// The label of the command that goes to the tab with this number (1 to 8).
pub fn go_to_tab(number: u8) -> &'static str {
    match number {
        1 => "Go to tab 1",
        2 => "Go to tab 2",
        3 => "Go to tab 3",
        4 => "Go to tab 4",
        5 => "Go to tab 5",
        6 => "Go to tab 6",
        7 => "Go to tab 7",
        8 => "Go to tab 8",
        _ => "Go to a tab",
    }
}

pub const ADDRESS: &str = "Address";
pub const ADDRESS_PLACEHOLDER: &str = "Search or enter an address";
pub const NOT_SECURE: &str = "Not secure";
pub const NO_TITLE: &str = "New tab";
pub const PAGE: &str = "Page";
pub const STATUS: &str = "Status";
/// Stands over the page's corner when the engine draws no more (issue #968).
pub const DRAWING_STOPPED: &str =
    "Pages can no longer be drawn. Close the window and start the browser again.";
/// The same, where the next start opens the pages of the tabs again (issue #1032).
pub const DRAWING_STOPPED_TABS_KEPT: &str = "Pages can no longer be drawn. Close the window and start the browser again: your tabs with web pages will open again.";

/// Stands over the page's corner once, when a graphics card that drew the pages is lost and
/// the processor has taken over (issue #1416).
pub const PAGES_BY_PROCESSOR: &str =
    "The graphics card stopped working. Pages are now drawn by the processor, which may be slower.";
/// Stands there at a start after the program ended while the card drew the pages (issue #2541).
pub const PAGES_AFTER_EARLY_END: &str = "The browser ended unexpectedly last time. This time pages are drawn by the processor, which may be slower.";
/// Stands there once, after it ended so for the second time with the same driver.
pub const PAGES_AFTER_EARLY_ENDS: &str = "The browser has ended unexpectedly more than once while the graphics card drew pages, so the processor draws them now. To try the card again, turn “Draw pages with the graphics card” off and on in Settings.";
/// What the window says once the engine draws no more.
pub fn drawing_stopped(tabs_come_back: bool) -> &'static str {
    if tabs_come_back {
        DRAWING_STOPPED_TABS_KEPT
    } else {
        DRAWING_STOPPED
    }
}
/// The name of the line under the toolbar, which is a status of its own: the other is the panel
/// over the page's corner.
pub const LINE_REGION: &str = "Message";
pub const TAB: &str = "Tab";
/// The window's own title bar, by the names that Windows gives its parts.
pub const MINIMIZE: &str = "Minimize";
pub const MAXIMIZE: &str = "Maximize";
pub const RESTORE: &str = "Restore";
pub const CLOSE_WINDOW: &str = "Close";
pub const SYSTEM_MENU_BAR: &str = "System Menu Bar";
pub const SYSTEM_MENU: &str = "System";

/// The names of the groups the controls are in, for whatever reads the interface to a person.
pub const TABS: &str = "Tabs";
pub const NAVIGATION: &str = "Navigation";

/// The line the self-check shows in the panel over the page, so that the screenshot records
/// that the interface can draw there.
pub const OVERLAY_DEMO: &str = "This panel is drawn by the window, over the page.";

pub const NOTHING_TYPED: &str = "Type an address.";
pub const NOT_AN_ADDRESS: &str =
    "That is not an address. Type a web address such as example.org, or the path of a file.";
/// Rule S3 of the address field: what is said of a `javascript:` address.
pub const NO_SCRIPTS: &str = "The address field does not run scripts.";
/// The Enter line (section 4.2 of the address field): its bold first word, and what follows.
pub const ENTER: &str = "Enter:";
pub const ENTER_SEARCH: &str = "search with {engine} for “{text}”";
pub const ENTER_GO: &str = "go to";
pub const ENTER_SWITCH: &str = "switch to the tab “{title}”";
pub const USER_DROPPED: &str =
    "The part before @ is a user name, not the site. It will not be sent.";
/// The kind of a row that goes to a tab that is open (rule G9).
pub const SWITCH_TO_TAB: &str = "Switch to tab";
/// How many rows stand under the Enter line, as a screen reader hears it (rule A5).
pub const NO_SUGGESTIONS: &str = "No suggestions.";
pub const ONE_SUGGESTION: &str = "1 suggestion.";
pub const SOME_SUGGESTIONS: &str = "{count} suggestions.";

// The new tab page (section 5.5 of the UX direction).
pub const NEW_TAB_SITES: &str = "Your sites";
pub const BLOCKED_CARD: &str = "Blocked in the last 7 days";
pub const BLOCKED_CARD_NOTE: &str =
    "ads and trackers. Counted on this computer, never sent anywhere.";
pub const RECENTLY_CLOSED: &str = "Recently closed";
// The row of tiles: "Add a site", its form, the menu of a tile and "Undo".
pub const ADD_SITE: &str = "Add a site";
pub const SITE_NAME: &str = "Name";
pub const SITE_ADDRESS: &str = "Address";
pub const SITE_SAVE: &str = "Save";
pub const SITE_CANCEL: &str = "Cancel";
pub const SITE_PIN: &str = "Pin";
pub const SITE_CHANGE: &str = "Change";
pub const SITE_MOVE_LEFT: &str = "Move left";
pub const SITE_MOVE_RIGHT: &str = "Move right";
pub const SITE_REMOVE: &str = "Remove";
pub const SITE_CLOSE: &str = "Close";
pub const SITE_UNDO: &str = "Undo";
/// The line beside "Undo", after the name of the tile.
pub const SITE_REMOVED: &str = "was removed.";
pub const SITES_FULL: &str = "12 sites are pinned. Remove one first.";
pub const SITE_BAD_ADDRESS: &str = "This address cannot be pinned.";
pub const SITE_TWICE: &str = "This address is pinned already.";
/// The words in the empty search field of the new tab page, with the chosen engine's name.
pub fn search_placeholder(engine: &str) -> String {
    format!("Search with {engine} or enter an address")
}

// "Customise this page" (issue #2661).
pub const CUSTOMISE: &str = "Customise this page";
pub const SHOW_SITES: &str = "Your sites";
pub const SHOW_OFTEN: &str = "Add sites I visit often";
pub const SHOW_SEARCH: &str = "Search field";
pub const SHOW_CARDS: &str = "Cards";
pub const BACKGROUND: &str = "Background";
pub const BACKGROUND_NIGHT: &str = "Night";
pub const BACKGROUND_DUSK: &str = "Dusk";
pub const BACKGROUND_FOREST: &str = "Forest";

// The welcome page (section 5.13 of the UX direction). It has no donation line and no choice of
// search engine, by the owner's decisions 4 and 2.
pub const WELCOME_TAB: &str = "Welcome";
pub const WELCOME_HEADING: &str = "Welcome";
pub const WELCOME_BLOCKS: &str = "This browser blocks ads and trackers.";
/// Said in the place of `WELCOME_BLOCKS` where nothing is blocked: a build started without lists,
/// with blocking switched off, or whose blocker could not start (issue #472, W3). The page says
/// what is true of the build, as the site button's panel does.
pub const WELCOME_BLOCKS_NOT_YET: &str = "This browser does not block ads and trackers yet.";
pub const WELCOME_SENDS_NOTHING: &str = "It sends nothing about you to the people who make it.";
pub const WELCOME_HONEST: &str = "It tells sites honestly what it is.";
pub const WELCOME_BROKEN: &str =
    "Some sites will not work yet. The button at the left of the address says how to report one.";
pub const WELCOME_OPTIONAL: &str =
    "Two things you can do now, or never. Neither is chosen for you.";
pub const WELCOME_BOOKMARKS: &str = "Bring in my bookmarks from a file";
pub const WELCOME_DEFAULT_BROWSER: &str = "Make this my default browser";
pub const WELCOME_CONTINUE: &str = "Continue";
pub const WELCOME_KEYS: &str = "Tab moves between the choices and Continue. Space or Enter ticks or clears a choice, or presses Continue.";
pub const DEFAULT_NOT_YET: &str = "Making this the default browser is not possible yet.";

/// Every sentence of the two pages, so that a test can look at all of them at once.
pub const START_PAGE_TEXT: [&str; 42] = [
    CUSTOMISE,
    SHOW_SITES,
    SHOW_OFTEN,
    SHOW_SEARCH,
    SHOW_CARDS,
    BACKGROUND,
    BACKGROUND_NIGHT,
    BACKGROUND_DUSK,
    BACKGROUND_FOREST,
    ADD_SITE,
    SITE_NAME,
    SITE_ADDRESS,
    SITE_SAVE,
    SITE_CANCEL,
    SITE_PIN,
    SITE_CHANGE,
    SITE_MOVE_LEFT,
    SITE_MOVE_RIGHT,
    SITE_REMOVE,
    SITE_CLOSE,
    SITE_UNDO,
    SITE_REMOVED,
    SITES_FULL,
    SITE_BAD_ADDRESS,
    SITE_TWICE,
    NEW_TAB_SITES,
    BLOCKED_CARD,
    BLOCKED_CARD_NOTE,
    RECENTLY_CLOSED,
    WELCOME_TAB,
    WELCOME_HEADING,
    WELCOME_BLOCKS,
    WELCOME_BLOCKS_NOT_YET,
    WELCOME_SENDS_NOTHING,
    WELCOME_HONEST,
    WELCOME_BROKEN,
    WELCOME_OPTIONAL,
    WELCOME_BOOKMARKS,
    WELCOME_DEFAULT_BROWSER,
    WELCOME_CONTINUE,
    WELCOME_KEYS,
    DEFAULT_NOT_YET,
];

/// The site button and its panel (`docs/design/ux/site-button.md`). The words are the
/// specification's, and every one of them is here, so that a person who translates the window finds
/// them in one place (rule SP10).
pub const BUTTON_NAME: &str = "Site information";
pub const MORE_THAN_99: &str = "99+";

// The connection (section 4.2).
pub const CONNECTION_ENCRYPTED: &str = "The connection is encrypted.";
pub const CONNECTION_ENCRYPTED_MORE: &str = "What you send and receive cannot be read or changed on the way. This says nothing about who runs the site.";
pub const CONNECTION_NOT_ENCRYPTED: &str = "The connection is not encrypted.";
pub const CONNECTION_NOT_ENCRYPTED_MORE: &str = "Anyone on the network between you and this site can read and change what you send and receive. Do not type passwords or card numbers here.";
pub const CONNECTION_THIS_COMPUTER_MORE: &str =
    "This page comes from this computer, so nothing travels over a network.";
pub const CONNECTION_UNVERIFIED: &str =
    "The connection is encrypted, but the site's certificate could not be checked.";
pub const CONNECTION_UNVERIFIED_MORE: &str =
    "You chose to go on. This site may not be the one its address names.";
pub const CONNECTION_WEAK: &str = "The connection is encrypted with an outdated method.";
pub const CONNECTION_WEAK_MORE: &str =
    "Someone on the network may be able to read or change what you send and receive.";
pub const CONNECTION_FILE: &str = "This page is a file on this computer.";
pub const CONNECTION_BROWSER: &str = "This page is part of the browser.";
pub const NOT_OVER_A_NETWORK: &str = "It was not loaded over a network.";
pub const CONNECTION_DATA: &str = "This page was written into its own address.";
pub const CONNECTION_DATA_MORE: &str = "It does not come from a site.";
pub const CONNECTION_UNKNOWN_MAKER: &str = "This page was made by another page.";
pub const CONNECTION_UNKNOWN_MAKER_MORE: &str = "Where that page came from is not known.";
pub const CONNECTION_FAILED: &str = "This page could not be loaded.";

pub fn nothing_from_is_on_screen(host: &str) -> String {
    format!("Nothing from {host} is on screen.")
}

// What the button says about the connection and about blocking, for assistive tools and the
// tooltip (rule SA1). The four sentences about a connection that is not secure are the ones the
// address field's description uses (rule SA2).
pub const DESCRIPTION_NOT_ENCRYPTED: &str =
    "Not secure. The connection to this site is not encrypted.";
pub const DESCRIPTION_THIS_COMPUTER: &str =
    "Not secure. The connection is not encrypted. This page comes from this computer.";
pub const DESCRIPTION_UNVERIFIED: &str = "Not secure. The site's certificate could not be checked.";
pub const DESCRIPTION_WEAK: &str =
    "Not secure. The connection is encrypted with an outdated method.";
pub const DESCRIPTION_BLOCKING_ON: &str = "Blocking is on.";
pub const DESCRIPTION_BLOCKING_OFF_HERE: &str = "Blocking is off for this site.";
pub const DESCRIPTION_BLOCKING_OFF_EVERYWHERE: &str = "Blocking is off for all sites.";
pub const DESCRIPTION_BLOCKING_NOT_WORKING: &str = "Blocking is not working.";

/// A whole number as the interface in English writes it: 1,204.
pub fn grouped(number: u32) -> String {
    let digits = number.to_string();
    let mut grouped = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    grouped
}

/// "1 request" and "11 requests": a form for one and a form for many (rule SP10).
pub fn requests(count: u32) -> String {
    if count == 1 {
        "1 request".to_owned()
    } else {
        format!("{} requests", grouped(count))
    }
}

pub fn blocking_is_on_and_blocked(count: u32) -> String {
    format!(
        "{DESCRIPTION_BLOCKING_ON} {} blocked on this page.",
        requests(count)
    )
}

pub fn requests_blocked_on_this_page(count: u32) -> String {
    format!("{} blocked on this page", requests(count))
}

// The headings of the panel for a page that is not from a site (section 5.3).
pub const HEADING_FILE: &str = "File on this computer";
pub const HEADING_BROWSER: &str = "Page of the browser";
pub const HEADING_NO_SITE: &str = "Page without a site";
pub const HEADING_NOT_LOADED: &str = "Page not loaded";

pub fn you_are_on(host: &str) -> String {
    format!("You are on {host}")
}

// The sections of the panel, which are groups with names (rule SA4).
pub const SECTION_CONNECTION: &str = "Connection";
pub const SECTION_BLOCKING: &str = "Blocking";
pub const SECTION_EMBEDDED: &str = "Embedded sites";
/// In the section "Embedded sites" (`docs/design/third-party.md`).
pub const EMBEDDED_REFUSED: &str = "This page uses other sites, and their cookies and data were refused. A sign-in or a payment here may not work.";
pub const EMBEDDED_ALLOWED: &str =
    "You let the other sites on this site use their cookies and data.";
pub const EMBEDDED_ALLOW: &str = "Allow on this site";
pub const EMBEDDED_REFUSE: &str = "Refuse again";
pub const EMBEDDED_PRIVATE: &str = "A private window always refuses this.";
// The tabs that a page asks for (`docs/design/ux/new-tabs.md`).
pub const SECTION_NEW_TABS: &str = "New tabs";
pub const NEW_TAB_BLOCKED_LABEL: &str = "New tab blocked";
pub const NEW_TAB_BLOCKED: &str = "A new tab was blocked. A page may open one for each click.";
pub const NEW_TAB_ALLOWED: &str = "This site may open tabs by itself, behind the page.";
pub const NEW_TAB_ALLOW: &str = "Allow new tabs on this site";
pub const NEW_TAB_REFUSE: &str = "Block new tabs on this site";
pub const NEW_TAB_PRIVATE: &str = "A private window opens a tab only for a click.";
pub const SECTION_MAY_DO: &str = "What this site may do";
pub const SECTION_NOT_WORKING: &str = "Site not working?";

// Blocking (section 5.4).
pub const SWITCH_LABEL: &str = "Block ads and trackers on this site";
pub const SWITCH_ON: &str = "On";
pub const SWITCH_OFF: &str = "Off";
pub const CHANGING_RELOADS: &str = "Changing this reloads the page.";
pub const SHOW: &str = "Show";
pub const SHOW_NAME: &str = "Show what was blocked";
pub const ROW_NOTHING_BLOCKED: &str = "Nothing blocked on this page so far.";
pub const ROW_NOTHING_ON_THIS_SITE: &str = "Nothing is blocked on this site.";
pub const ROW_OFF_EVERYWHERE: &str = "Blocking is turned off for all sites.";
pub const ROW_NOT_WORKING: &str = "Blocking is not working: its lists could not be loaded.";
pub const WAITING_NOW_OFF: &str =
    "This page was loaded with blocking on. Reload it to load what was blocked.";
pub const WAITING_NOW_ON: &str =
    "This page was loaded with blocking off. Reload it to block what it loads.";
pub const WAITING_FORM_OFF: &str = "Blocking is now off for this site. This page was not reloaded, because that would send your form again.";
pub const WAITING_FORM_ON: &str = "Blocking is now on for this site. This page was not reloaded, because that would send your form again.";
pub const RELOAD_AND_SEND: &str = "Reload and send the form again";

// What this site may do (section 5.5). Nothing is remembered yet, and the site has to ask.
pub const MAY_DO_NOTHING: &str = "Nothing beyond showing its pages. It has to ask first.";

// Site not working? (section 5.6). Step 2 belongs to the report of the broken-site flow.
pub const STEP_ONE_NUMBER: &str = "1.";
pub const STEP_ONE_BUTTON: &str = "Turn blocking off for this site and reload";
pub const STEP_ONE_ALREADY_OFF: &str = "1. Blocking is already off for this site.";
pub const STEP_ONE_NOT_ON: &str = "1. Blocking is not on.";
/// Step 2 of "Site not working?" (rule SP11 of the site button): the sentence drawn beside the
/// button, and the button, which opens the report page (rule NR1 of `broken-site.md`).
pub const STEP_TWO_BESIDE: &str = "2. Still not working?";
pub const STEP_TWO_BUTTON: &str = "Tell us about it";

/// The name of the last part of the panel, and its one button (rule SD8).
pub const SECTION_SETTINGS: &str = "Settings";
pub const SETTINGS_FOR_ALL: &str = "Settings for all sites";

// The site's data (section 5.7).

/// The name of the part of the panel about what the site has stored.
pub const SECTION_SITE_DATA: &str = "Site data";
pub const CLEAR_SITE_DATA: &str = "Clear this site's cookies and data";
pub const CLEAR_PRIVATE: &str =
    "In a private window, what a site stores is deleted when the last private window is closed.";
pub const CLEAR_CANCEL: &str = "Cancel";
pub const CLEAR_CONFIRM: &str = "Clear";

/// The heading of the question before the site's data is cleared (rule SD3).
pub fn clear_question(site: &str) -> String {
    format!("Clear cookies and data for {site}?")
}

/// What the question says will happen (rule SD3). A private window clears only what private
/// windows hold (rule SD7).
pub fn clear_explanation(site: &str, private: bool) -> String {
    if private {
        return format!(
            "You will be signed out of {site} in private windows, and what it has stored in \
             private windows will be removed. Open pages of {site} in private windows will be \
             reloaded."
        );
    }
    format!(
        "You will be signed out of {site}, and what it has stored on this computer will be \
         removed. Open pages of {site} will be reloaded."
    )
}

/// What is said once it is done (rule SA6).
pub fn site_cleared(site: &str) -> String {
    format!("Cookies and data cleared for {site}.")
}

// The list behind "Show" (section 8).
pub const LIST_TITLE: &str = "Blocked on this page";
pub const UPDATE_LIST: &str = "Update list";
pub const COPY_LIST: &str = "Copy list";

pub fn blocked_summary(requests_blocked: u32, sites: u32) -> String {
    let sites_words = if sites == 1 {
        "1 site".to_owned()
    } else {
        format!("{} sites", grouped(sites))
    };
    let was = if requests_blocked == 1 { "was" } else { "were" };
    format!(
        "{} to {sites_words} {was} blocked on this page.",
        requests(requests_blocked)
    )
}

pub fn and_more_not_listed(count: u32) -> String {
    format!("and {} more that are not listed", grouped(count))
}

pub fn times(count: u32) -> String {
    format!("{} times", grouped(count))
}

pub fn more_blocked_since(count: u32) -> String {
    format!(
        "{} more blocked since this list was opened.",
        grouped(count)
    )
}

/// The name of a site's row in the list (rule SA9): "tracker.example, 6 requests".
pub fn site_row_name(site: &str, count: u32) -> String {
    format!("{site}, {}", requests(count))
}

// What the panel announces after the person's own actions, without moving the keyboard (rule SA6).
pub fn blocking_turned(site: &str, off: bool, reloading: bool) -> String {
    let state = if off { "off" } else { "on" };
    if reloading {
        format!("Blocking is {state} for {site}. Reloading the page.")
    } else {
        format!("Blocking is {state} for {site}. The page was not reloaded.")
    }
}

pub const LIST_COPIED: &str = "List copied.";
pub const PANEL_CLOSED_PAGE_CHANGED: &str = "Site information closed. The page changed.";

/// What a control is, for whatever reads the interface to a person later.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Role {
    Button,
    TextField,
    Tab,
    Status,
    Group,
}

/// A control, with the name and role that the accessibility tree is built from (`access.rs`). Iced
/// has no place to put them (`docs/shell.md`), so the tree is made beside the window. The name of
/// a tab is the words drawn on it at the time; the name here is what the tab is called as a kind
/// of control.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Control {
    pub name: &'static str,
    pub role: Role,
}

/// Every control of the window.
pub const CONTROLS: [Control; 9] = [
    Control {
        name: BACK,
        role: Role::Button,
    },
    Control {
        name: FORWARD,
        role: Role::Button,
    },
    Control {
        name: RELOAD,
        role: Role::Button,
    },
    Control {
        name: NEW_TAB_COMMAND,
        role: Role::Button,
    },
    Control {
        name: menu::MENU,
        role: Role::Button,
    },
    Control {
        name: ADDRESS,
        role: Role::TextField,
    },
    Control {
        name: TAB,
        role: Role::Tab,
    },
    Control {
        name: STATUS,
        role: Role::Status,
    },
    Control {
        name: PAGE,
        role: Role::Group,
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_title_is_the_page_then_the_name() {
        assert_eq!(window_title(Some("Page one")), "Page one - Preck");
        assert_eq!(window_title(Some("")), "Preck");
        assert_eq!(window_title(None), "Preck");
    }

    #[test]
    fn the_two_pages_name_no_product_and_never_mention_donations() {
        for text in START_PAGE_TEXT {
            let lower = text.to_lowercase();
            // The codename is written in two pieces so that a search of the sources for it finds
            // only real uses.
            assert!(!lower.contains(concat!("si", "su")), "{text:?}");
            assert!(!lower.contains("preck"), "{text:?}");
            assert!(!lower.contains("donat"), "{text:?}");
            assert!(!lower.contains("search engine"), "{text:?}");
            assert!(!lower.contains("qwant"), "{text:?}");
            assert!(!lower.contains("brave"), "{text:?}");
        }
    }

    #[test]
    fn every_control_has_a_name() {
        for control in CONTROLS {
            assert!(!control.name.is_empty());
        }
    }
}
