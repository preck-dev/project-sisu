// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Every word of the settings page that is the specification's own (`docs/design/ux/settings.md`,
//! section 12.1), the words it takes from other specifications (section 12.2), and the few words
//! of this build that no specification has (at the end). A test compares each with its table.
//!
//! The braces mark a place for a value; `fill` puts it in.

pub const TITLE: &str = "Settings";
pub const SEARCH_LABEL: &str = "Search settings";
pub const SEARCH_ONE: &str = "1 setting matches \"{text}\".";
pub const SEARCH_MANY: &str = "{n} settings match \"{text}\".";
pub const SEARCH_NONE: &str = "No setting matches \"{text}\".";
pub const FILTER_LEAVES: &str = "Only settings that can send something";
pub const FILTER_SAYS: &str = "Show the settings that can send something from this computer";
pub const FILTER_HEADING: &str = "Settings that can send something from this computer";
pub const PRIVACY_PAGE_SAYS: &str = "What sites may store and see, and what is blocked.";
pub const GENERAL_PAGE_SAYS: &str = "What the browser does when it starts.";
pub const SEARCH_PAGE_SAYS: &str = "Which search engine is used, and what is sent to it.";
pub const APPEARANCE_PAGE_SAYS: &str = "How the browser's own windows look.";
pub const KEYBOARD_PAGE_SAYS: &str = "Which keys carry out which command.";
pub const ACCESSIBILITY_PAGE_SAYS: &str = "What makes web pages easier to see.";
pub const ABOUT_PAGE_SAYS: &str = "Which version this is, how it is updated, and on what terms.";
pub const CAT_GENERAL: &str = "General";
pub const CAT_PRIVACY: &str = "Privacy and protection";
pub const CAT_SEARCH: &str = "Search";
pub const CAT_APPEARANCE: &str = "Appearance";
pub const CAT_KEYBOARD: &str = "Keyboard";
pub const CAT_ACCESSIBILITY: &str = "Accessibility";
pub const CAT_ABOUT: &str = "About";
pub const CAT_LIST: &str = "Categories";
pub const ON: &str = "On";
pub const OFF: &str = "Off";
pub const CHANGED_MARK: &str = "Changed by you";
pub const PUT_BACK: &str = "Put back";
pub const PUT_BACK_NAME: &str = "Put back: {name}";
pub const REMOVE_NAME: &str = "Remove {entry}";
pub const CANCEL: &str = "Cancel";
pub const REMOVE_ALL: &str = "Remove all";
pub const AS_SYSTEM: &str = "The same as the system";
pub const FIXED_LINE: &str =
    "Fixed in the file fixed-settings.json beside the program. It cannot be changed here.";
pub const FIXED_UNREAD: &str = "An entry of the file fixed-settings.json is not used: {name}.";
pub const FIXED_UNREAD_FILE: &str =
    "The file fixed-settings.json could not be read and is not used.";
pub const FIXED_NO_CHECK: &str = "This copy does not check for updates.";
pub const PRIVATE_LINE: &str = "Settings are the same in every window. A change you make here is kept after this private window is closed.";
pub const PAGES_LINE: &str = "Pages that are open follow this after they are reloaded.";
pub const G_START: &str = "When the browser starts";
pub const STARTUP_NAME: &str = "When the browser starts, open";
pub const STARTUP_NEW: &str = "A new tab";
pub const STARTUP_LAST: &str = "The tabs of last time";
pub const STARTUP_SAYS: &str = "Sets what the browser opens when you start it; with the tabs of last time, their pages are loaded again, so those sites are contacted at every start.";
pub const STARTUP_NOTE: &str =
    "After an update or a crash your tabs come back, whichever is chosen.";
pub const G_DEFAULT: &str = "Default browser";
pub const DEFAULT_SAYS: &str =
    "The default browser is the one that opens when you click a link in another program.";
pub const DEFAULT_YES: &str = "This is your default browser.";
pub const DEFAULT_NO: &str = "This is not your default browser.";
pub const DEFAULT_BUTTON: &str = "Make this the default browser";
pub const DEFAULT_SYSTEM: &str = "The system's own settings open, and you choose there.";
pub const G_DOWNLOADS: &str = "Downloads";
pub const DOWNLOADS_NAME: &str = "Save downloaded files in";
pub const DOWNLOADS_SAYS: &str = "Files you download are saved in this folder.";
pub const DOWNLOADS_CHANGE: &str = "Choose a folder";
pub const G_NEWTAB: &str = "New tab page";
pub const NEWTAB_NAME: &str = "Show how much was blocked";
pub const NEWTAB_SAYS: &str = "The new tab page shows one line that counts the requests blocked in the last 7 days, counted on this computer and sent nowhere.";
pub const MODE_UF_ON: &str =
    "User-friendly is on. Cookies and site data are kept when you close the browser.";
pub const MODE_PF_ON: &str = "Privacy first is on. Cookies and site data are deleted when you close the browser, except for the sites to keep.";
pub const MODE_PAGES: &str =
    "Pages that are open follow the new mode fully after they are reloaded.";
pub const Q_PF_HEADING: &str = "Switch to Privacy first?";
pub const Q_CLOSE_BODY: &str = "Nothing is deleted now. When you next close the browser, cookies and site data of every site are deleted, and you are signed out of every site. To stay signed in to a site, add it to \"Sites to keep\" before you close the browser.";
pub const Q_PF_YES: &str = "Switch to Privacy first";
pub const Q_UF_HEADING: &str = "Switch to User-friendly?";
pub const Q_UF_YES: &str = "Switch to User-friendly";
pub const Q_PUT_BACK: &str =
    "These settings, which you changed by hand, will follow the mode again: {settings}.";
pub const G_SETS: &str = "What this mode sets";
pub const GROUP_EMBEDDED: &str = "Embedded sites";
pub const THIRD_NAME: &str = "Cookies and data of embedded sites";
pub const THIRD_SAYS: &str = "Whether a site shown inside another site, like an ad or a video, can use cookies and keep data there. Private windows always refuse it.";
pub const THIRD_REFUSED: &str = "Refused";
pub const THIRD_ALLOWED: &str = "Allowed";
pub const EXCEPTED_NAME: &str = "Sites where embedded sites are allowed";
pub const EXCEPTED_SAYS: &str = "On these sites, embedded sites can use cookies and keep data, because you allowed it in the panel of the site button.";
pub const EXCEPTED_EMPTY: &str = "No site has an exception.";
pub const Q_EXCEPTED_ALL_HEADING: &str =
    "Remove all {n} sites from \"Sites where embedded sites are allowed\"?";
pub const Q_EXCEPTED_ALL_BODY: &str = "Embedded sites will be refused cookies and data again on these sites. Pages that are open follow this after they are reloaded.";
pub const GROUP_NEW_TABS: &str = "New tabs";
pub const POPUPS_NAME: &str = "Sites that may open new tabs";
pub const POPUPS_SAYS: &str = "On these sites, pages can open tabs without a click, because you allowed it in the panel of the site button. Clearing your answers to sites empties this list too.";
pub const POPUPS_EMPTY: &str = "No site may open tabs without a click.";
pub const Q_POPUPS_ALL_HEADING: &str =
    "Remove all {n} sites from \"Sites that may open new tabs\"?";
pub const Q_POPUPS_ALL_BODY: &str = "On these sites, a page will need a click again to open a tab.";
pub const CLOSE_SAYS: &str =
    "Deleting them signs you out of every site except those you choose to keep.";
pub const Q_CLOSE_HEADING: &str = "Delete cookies and site data at every close?";
pub const Q_CLOSE_YES: &str = "Delete at every close";
pub const HTTP_SAYS: &str = "Opens at once, or only after you agree.";
pub const HTTPS_ONLY_DRAWN: &str = "Ask first";
pub const G_KEEP: &str = "Sites to keep";
pub const KEEP_SAYS: &str = "Cookies and site data of these sites are kept when the rest is deleted at close; what other sites shown inside them have stored is not.";
pub const KEEP_UNUSED: &str =
    "This list is used only while cookies and site data are deleted at close.";
pub const KEEP_EMPTY: &str = "No site is on this list.";
pub const KEEP_REMOVED: &str = "{site} will be signed out when you next close the browser, unless you add it again before then.";
pub const ADD_SITE: &str = "Add a site";
pub const ADD_FIELD: &str = "Site name, such as example.org";
pub const ADD_BAD: &str = "\"{text}\" is not the name of a site.";
pub const Q_KEEP_ALL_HEADING: &str = "Remove all {n} sites from \"Sites to keep\"?";
pub const Q_KEEP_ALL_BODY: &str = "While cookies and site data are deleted at close, these sites will be signed out when you next close the browser.";
pub const BLOCKING_NAME: &str = "Block ads and trackers";
pub const BLOCKING_SAYS: &str = "On every site, unless you turn it off for one in its site panel.";
pub const OFFSITES_NAME: &str = "Sites where blocking is off";
pub const OFFSITES_SAYS: &str = "On these sites nothing is blocked, so their advertising and tracking services are contacted; you turned blocking off for them in the panel of the site button.";
pub const OFFSITES_EMPTY: &str = "Blocking is not off for any site.";
pub const Q_OFFSITES_ALL_HEADING: &str =
    "Remove all {n} sites from \"Sites where blocking is off\"?";
pub const Q_OFFSITES_ALL_BODY: &str = "Blocking will be on again on these sites. Pages that are open follow this after they are reloaded.";
pub const LISTS_FAILED: &str = "The lists could not be updated since {date}.";
pub const G_CLEAR: &str = "Clear what has been stored";
pub const CLEAR_NAME: &str = "Clear browsing data";
pub const CLEAR_SAYS: &str = "History, cookies, cached files";
pub const G_PERM: &str = "What sites may ask for";
pub const PERM_ASK: &str = "Sites ask first";
pub const PERM_BLOCK: &str = "No site may ask";
pub const PERM_SAYS: &str = "Decides whether a site may ask to {what}; with \"No site may ask\", every request is refused without a question.";
pub const TAKEBACK_NAME: &str = "Take back an allowance that has not been used for";
pub const TAKEBACK_VALUE: &str = "{n} weeks";
pub const TAKEBACK_SAYS: &str = "An \"Always allow\" that has not been used for this long is taken back, and the site has to ask again.";
pub const ANSWERS_NAME: &str = "Your answers to sites";
pub const ANSWERS_SAYS: &str =
    "Every site you have answered with \"Always allow\" or \"Block\", with what it asked for.";
pub const ANSWERS_EMPTY: &str = "You have not given any site a lasting answer.";
pub const ANSWERS_UNUSED: &str = "Not used while no site may ask for this.";
pub const Q_ANSWERS_ALL_HEADING: &str = "Remove all {n} answers?";
pub const Q_ANSWERS_ALL_BODY: &str =
    "Sites you blocked will be able to ask again, and sites you allowed will have to ask again.";
pub const G_ENGINE: &str = "Search engine";
pub const ENGINE_SAYS: &str = "What you type in the address field that is not an address is sent to this search engine when you press Enter.";
/// The heading over light or dark and the text size.
pub const COLOURS_AND_TEXT: &str = "Colours and text size";
pub const THEME_NAME: &str = "Colours";
pub const THEME_LIGHT: &str = "Light";
pub const THEME_DARK: &str = "Dark";
pub const THEME_SAYS: &str =
    "Sets the colours of the browser's own windows; web pages are not changed.";
pub const THEME_KAAMOS: &str =
    "Kaamos is dark only, so this choice does nothing while Kaamos is chosen.";
pub const PALETTE_NAME: &str = "Palette";
pub const PALETTE_SAYS: &str =
    "Sets which palette the browser's own windows are drawn in; web pages are not told.";
pub const PALETTE_FJORD: &str = "Fjord";
pub const PALETTE_FJORD_SAYS: &str = "Cool slate greys with a clear blue. Calm and familiar.";
pub const PALETTE_BIRCH: &str = "Birch";
pub const PALETTE_BIRCH_SAYS: &str =
    "Warm paper greys with a forest green. Soft and Nordic, easy on the eyes.";
pub const PALETTE_AURORA: &str = "Aurora";
pub const PALETTE_AURORA_SAYS: &str =
    "Neutral greys with a violet accent. A little more playful and distinct.";
pub const PALETTE_KAAMOS: &str = "Kaamos";
pub const PALETTE_KAAMOS_SAYS: &str = "For OLED screens: true black with an ice blue. Named after the Finnish word for the polar night. Dark only.";
pub const GRAPHICS_CARD_NAME: &str = "Draw pages with the graphics card";
pub const GRAPHICS_CARD_SAYS: &str = "Makes scrolling smoother where the card's driver has been tried with this browser. Turn it off if pages look wrong or the browser ends by itself. It takes effect when you next start the browser.";
pub const SEPARATE_PROCESSES_NAME: &str = "Run pages in processes of their own";
pub const SEPARATE_PROCESSES_SAYS: &str = "A page that fails then usually does not end the whole browser, and the browser uses more memory. This does not protect you from a harmful page. It takes effect when you next start the browser.";
pub const MOTION_PAGES_NAME: &str = "Ask websites for less motion";
pub const MOTION_PAGES_SAYS: &str = "Asks every web page to show less motion, which not every page does. Every page can tell that you asked, and few people do, so it helps to recognise you.";
pub const MOTION_PAGES_LEAVES: &str =
    "Nothing is sent. Every page can tell that you asked for less motion";
pub const MOTION_SYSTEM: &str =
    "Your system asks for less motion. Websites are not told unless you turn this on.";
pub const CONTRAST_THEME: &str = "Windows has a contrast theme on, so the system's colours are used. The palette is used again when the theme is off.";
pub const TEXT_NAME: &str = "Text size of the browser's own windows";
pub const TEXT_SAYS: &str = "Makes the text of tabs, menus, panels and the browser's own pages larger, on top of the size the system sets; it does not change web pages.";
pub const BAR_NAME: &str = "Show the bookmarks bar";
pub const BAR_NEWTAB: &str = "On the new tab page only";
pub const BAR_ALWAYS: &str = "Always";
pub const BAR_SAYS: &str = "The bookmarks bar is a row of your bookmarks under the toolbar.";
pub const KEYS_NAME: &str = "Commands and their keys";
pub const KEYS_SAYS: &str = "Every command of the browser with the keys that carry it out; a key you change works at once, in every window.";
pub const KEY_CHANGE: &str = "Change";
pub const KEY_ADD: &str = "Add a key";
pub const KEY_PRESS: &str = "Press the new keys, or Escape to cancel.";
pub const KEY_TAKEN: &str = "{keys} is used by \"{command}\".";
pub const KEY_TAKE: &str = "Use it here instead";
pub const KEY_BAD: &str =
    "{keys} cannot be used: a key needs Ctrl or Alt with it, or must be a function key.";
pub const KEY_SYSTEM: &str = "{keys} is kept by the system.";
pub const KEY_FIXED: &str = "These keys cannot be changed: Settings itself is used with them.";
pub const KEY_NONE: &str = "No key";
pub const MOTION_NAME: &str = "Motion";
pub const MOTION_REDUCE: &str = "Reduce motion";
pub const MOTION_SAYS: &str = "With less motion, the browser's own windows do not slide or fade, and what shows that a page is loading stands still; web pages are not changed.";
pub const FOCUS_NAME: &str = "Stronger focus outline";
pub const FOCUS_SAYS: &str = "Draws a thicker outline, in two colours, around the control that the keyboard is on, in the browser's own windows.";
pub const CONTRAST_NAME: &str = "Contrast";
pub const CONTRAST_HIGH: &str = "High contrast";
pub const CONTRAST_SAYS: &str = "Draws the browser's own windows in high-contrast colours, also when the system does not ask for them; web pages are not changed.";
pub const ZOOM_NAME: &str = "Zoom for web pages";
pub const ZOOM_SAYS: &str =
    "Opens every web page larger or smaller by this much; a page can work out that it is zoomed.";
pub const G_VERSION: &str = "This version";
pub const WHATSNEW_NAME: &str = "What is new in this version";
pub const WHATSNEW_SAYS: &str = "Lists what changed in this version; it comes with the browser, and opening it fetches nothing.";
pub const G_TEXTS: &str = "Terms and privacy";
pub const TERMS_SAYS: &str =
    "The terms of use of this browser, in every version, with the one you accepted marked.";
pub const PRIVACY_SAYS: &str =
    "The privacy notice of this browser, in every version, with the one you were shown marked.";
pub const VERSIONS_HEADING: &str = "Versions";
pub const VERSIONS_FROM: &str = "Applies from {date}";
pub const VERSIONS_ACCEPTED: &str = "You accepted this version on {date}.";
pub const VERSIONS_SHOWN: &str = "You were shown this version on {date}.";
pub const VERSIONS_INSTALLER: &str = "in the installer";
pub const VERSIONS_READ: &str = "Read";
pub const G_LICENCES: &str = "Licences";
pub const LICENCES_NAME: &str = "Licences and notices";
pub const LICENCES_SAYS: &str =
    "The licences and notices of every part of this browser, and the address of its source code.";
pub const LICENCES_NOT_OPENED: &str = "The licences could not be opened. Nothing else was changed. Start the browser with --licences to try again.";
pub const G_REPORT: &str = "Problems";
pub const REPORT_NAME: &str = "Report a problem";
pub const REPORT_SAYS: &str = "Opens a report that you can read in full before anything is sent.";
pub const RESET_BUTTON: &str = "Put all settings back";
pub const RESET_Q_HEADING: &str = "Put all settings back?";
pub const RESET_Q_CHANGES: &str = "These settings will change:";
pub const RESET_Q_NONE: &str = "No other setting has been changed.";
pub const RESET_ROW: &str = "{name}: \"{from}\" becomes \"{to}\".";
pub const RESET_KEYS: &str = "Keyboard: {n} commands get their own keys back.";
pub const RESET_WARN_CLOSE: &str = "Cookies and site data will again be deleted when you close the browser, and you will be signed out of every site that is not on \"Sites to keep\".";
pub const RESET_WARN_UPDATES: &str = "This browser will again ask its makers' server about once a day whether there is a newer version.";
pub const RESET_WARN_LISTS: &str =
    "This browser will again ask its makers' server about once a day for newer blocking lists.";
pub const RESET_WARN_ENGINE: &str = "What you search for will be sent to {engine}.";
pub const RESET_WARN_TABS: &str = "The pages of your tabs will be loaded again at every start.";
/// What putting back `location.source` from the system's service to the place does to the answers
/// of sites (rule LO5 of `docs/design/location.md`): an allowance holds for the source it was given
/// under.
pub const RESET_WARN_SOURCE: &str = "Sites that you allowed to know your location while it came from this computer's location service will be asked again.";
pub const RESET_BOX: &str = "Also put back the text size and the settings under Accessibility";
pub const RESET_UNTOUCHED: &str = "Not touched: your protection mode ({mode}), history, bookmarks, downloads, passwords, cookies and what sites have stored, your answers to sites, and the lists \"Sites to keep\", \"Sites where blocking is off\", \"Sites where embedded sites are allowed\" and \"Sites that may open new tabs\".";
pub const RESET_FIXED: &str =
    "Settings that are fixed in the file fixed-settings.json stay as they are.";
pub const RESET_CHECKS: &str =
    "The two checks under About and under Privacy and protection stay as you set them.";
pub const RESET_CHECK_UPDATES: &str = "The check for updates under About stays as you set it.";
pub const RESET_CHECK_LISTS: &str =
    "The updating of the blocking lists under Privacy and protection stays as you set it.";
pub const RESET_YES: &str = "Put all back";
pub const RESET_NOTHING: &str = "Nothing to put back: no setting has been changed.";
pub const RESET_DONE: &str = "The settings were put back.";
pub const RESET_NONE_DONE: &str = "Nothing was put back.";
pub const RESET_UNDO: &str = "Undo";
pub const RESET_UNDONE: &str = "Your settings are as they were before.";
pub const NEW_HEADING: &str = "Two new settings";
pub const NEW_INTRO: &str = "This version can check for updates and for newer blocking lists by itself. Neither is on unless you turn it on. You find both again in Settings, under About and under Privacy and protection.";
pub const NEW_DONE: &str = "Done";
pub const NONE_LANGUAGE: &str =
    "This browser is in English only for now, so it has no language setting.";
pub const NONE_TELEMETRY: &str = "This browser has no telemetry, so there is no setting for it.";
pub const NONE_ACCOUNT: &str = "This browser has no account and no sync.";
pub const NONE_CRASH: &str = "A crash report is sent only if you say yes after a crash, each time; there is no setting for it.";
pub const NONE_TABS: &str = "Tabs are along the top; there is no setting for where they are.";
pub const NONE_EXTENSIONS: &str = "This browser has no extensions yet.";
pub const NONE_PASSWORDS: &str = "This browser has no password manager yet.";
pub const NONE_VIDEO: &str = "This browser cannot play protected video yet.";

// Section 12.2: words taken from the other specifications, as they stand there.
pub const MODE_GROUP: &str = "Protection mode";
pub const MODE_UF: &str = "User-friendly";
pub const UF_1: &str = "You stay signed in to sites when you close the browser.";
pub const UF_3: &str = "A page without encryption opens, marked \"Not secure\".";
pub const MODE_PF: &str = "Privacy first";
pub const PF_1: &str = "Every time you close the browser, cookies and site data are deleted, so you are signed out of every site.";
pub const PF_3: &str = "A page without encryption opens only after you agree.";
pub const PF_WARNING: &str = "Some sites will not work properly, and some logins will not be kept.";
pub const CMP_EMBEDDED: &str = "Cookies of a site shown inside another site";
pub const CMP_EMBEDDED_UF: &str = "Kept apart for each site it is shown in";
pub const CMP_EMBEDDED_PF: &str = "Not stored and not sent";
pub const CMP_CLOSE: &str = "Cookies and site data when you close the browser";
pub const CMP_CLOSE_UF: &str = "Kept";
pub const CMP_CLOSE_PF: &str = "Deleted, except for sites you choose to keep";
pub const CMP_HTTP: &str = "Pages without encryption";
pub const CMP_HTTP_UF: &str = "Opened, marked \"Not secure\"";
pub const CMP_HTTP_PF: &str = "Tried with encryption first; opened without it only after you agree";
pub const CMP_BLOCKING: &str = "Blocking ads and trackers";
pub const S1_TERMS_HEADING: &str = "Terms of use";
pub const S1_PRIVACY_HEADING: &str = "Privacy notice";
pub const FULL_VERSION: &str = "Version: {id}";
pub const ABOUT_VERSION: &str = "Version {version}";
pub const ABOUT_NEWEST: &str = "This is the newest version.";
pub const ABOUT_WAITING: &str =
    "Version {version} has been downloaded. It is installed when you next start the browser.";
pub const ABOUT_LAST: &str = "Last checked: {when}";
pub const ABOUT_FAILED: &str = "Updates could not be checked since {date}.";
pub const UPDATES_SWITCH: &str = "Check for updates automatically";
pub const UPDATES_NOTE: &str = "About once a day, this browser asks its makers' server whether there is a newer version, and downloads it if there is. The question is the same from every copy of this browser and says nothing about you. A download shows only which kind of computer it is for. The server sees the internet address it comes from, as every server does.";
pub const UPDATES_OFF: &str = "Automatic checks are off. This browser learns of security fixes only when you press \"Check now\".";
pub const CHECK_NOW: &str = "Check now";
pub const PACKAGED_NOTE: &str = "Updates for this copy come from where you installed it.";
pub const LISTS_SWITCH: &str = "Keep the blocking lists up to date";
pub const LISTS_NOTE: &str = "About once a day, this browser asks its makers' server for newer lists of ads and trackers to block. The request is the same from every copy of this browser and says nothing about you. The server sees the internet address it comes from, as every server does.";
pub const LISTS_DATE: &str = "Lists from {date}";
pub const LISTS_OFF: &str = "The lists are not being updated. Ads and trackers that are newer than {date} may not be blocked.";
pub const ROW_LOCATION: &str = "Use your location";
pub const ROW_CAMERA: &str = "Use your camera";
pub const ROW_MICROPHONE: &str = "Use your microphone";
pub const ROW_NOTIFICATIONS: &str = "Show notifications";
pub const ROW_CLIPBOARD: &str = "Read your clipboard";
pub const STATE_ALWAYS: &str = "always allowed";
pub const STATE_BLOCK: &str = "blocked";
pub const BTN_REMOVE: &str = "Remove";
pub const SUGG_LABEL: &str = "Show suggestions from {engine} as you type";
pub const SUGG_SAYS: &str = "Each letter you type in the address field is sent to {engine} as you type it, before you press Enter.";
pub const SUGG_WHAT: &str = "What is sent";
pub const SUGG_SENT: &str = "Sent to {engine}: the text in the address field, each time it changes while you type. As with any connection, {engine} also sees your IP address and the name and version of this browser.";
pub const SUGG_NOT_SENT: &str = "Not sent: cookies, or anything else that identifies you or this copy of the browser; the page you are on; your history, bookmarks or open tabs; anything you type in a private window; text that looks like an address or the path of a file, from its first dot, slash or colon on; text with an @ sign in it; text you paste, until you type after it.";
pub const SUGG_NONE: &str = "{engine} does not offer suggestions.";
pub const SUGG_CHANGED: &str = "Turned off because the search engine changed.";

// The words of the Network group (section 12.1, changed with the proxy, #539).
pub const GROUP_NETWORK: &str = "Network";
pub const SET_PROXY_NAME: &str = "Proxy";
pub const SET_PROXY_SAYS: &str = "Decides whether this browser connects to sites itself or sends everything, names included, through a proxy, which then sees which sites you contact.";
pub const PROXY_NONE: &str = "No proxy";
pub const PROXY_SYSTEM: &str = "The system's proxy settings";
pub const PROXY_MANUAL: &str = "A proxy you set";
pub const SET_SERVER_NAME: &str = "Proxy server";
pub const SET_SERVER_SAYS: &str = "The proxy that everything is sent to when you set one; your user name and password reach it unencrypted.";
pub const SERVER_KIND: &str = "Kind";
pub const SERVER_HTTP: &str = "HTTP";
pub const SERVER_SOCKS: &str = "SOCKS5";
pub const SERVER_HOST: &str = "Server";
pub const SERVER_PORT: &str = "Port";
pub const SERVER_USER: &str = "User name (optional)";
pub const SERVER_INCOMPLETE: &str =
    "Pages will not load until the server and the port are filled in.";
pub const SET_BYPASS_NAME: &str = "Sites that do not use the proxy";
pub const SET_BYPASS_SAYS: &str = "These sites are contacted directly, so they see your internet address and your system looks up their names.";
pub const SYSTEM_USES: &str = "Your system names {server}.";
pub const SYSTEM_NONE: &str = "Your system names no proxy, so this browser connects directly.";
pub const SYSTEM_ENV_ONLY: &str =
    "Only the proxy environment variables are read, not your desktop's settings.";
pub const SYSTEM_UNREADABLE: &str = "Your system's proxy settings cannot be used. Pages will not load until you choose another setting here.";
pub const PROXY_UNREADABLE: &str = "Your settings cannot be read, so the browser does not know whether you use a proxy. Pages will not load until you choose here.";
pub const SYSTEM_STAR: &str =
    "Your system's exception \u{201c}*\u{201d} is not used: everything goes through the proxy.";
pub const PROXY_OFF_QUESTION: &str = "Stop using the proxy?";
pub const PROXY_OFF_SAYS: &str =
    "Sites will see your internet address, and your system will look up their names.";
pub const PROXY_OFF_YES: &str = "Stop using the proxy";
pub const PASSWORD_QUESTION: &str = "The proxy asks for a password for {user}.";
pub const PASSWORD_FIELD: &str = "Password";
pub const PASSWORD_YES: &str = "Use this password";
pub const PROXY_DOWN: &str =
    "The proxy did not answer. The page was not loaded, and nothing was sent around the proxy.";
pub const PROXY_REFUSED: &str =
    "The proxy refused the user name or password. Nothing was sent around the proxy.";
pub const PROXY_BAD: &str = "The proxy cannot be used as it is set. Nothing was sent around it.";
pub const ONION_NO_PROXY: &str =
    "An address ending in .onion can be opened only through a proxy that reaches it.";
pub const RESET_PROXY_KEPT: &str = "Your proxy settings are not changed.";

// Words that this build has and no specification gives. Each stands for a fact that the page must
// state and that the specification of the page does not foresee (`docs/shell.md`, "Settings").

/// The heading of the page for a load that failed because of the proxy.
pub const PROXY_PAGE_HEADING: &str = "The page was not loaded";
/// The button of that page (section 6 of the design of proxy settings).
pub const OPEN_SETTINGS: &str = "Open settings";
/// The one line of the list of sites that do not use the proxy while it is empty.
pub const BYPASS_EMPTY: &str = "No sites. Everything goes through the proxy.";
/// The question of "Remove all" under the sites that do not use the proxy (rule EP5).
pub const Q_BYPASS_ALL_HEADING: &str = "Remove all {n} sites from the list?";
pub const Q_BYPASS_ALL_BODY: &str = "They will be reached through the proxy again.";
/// What a person loses on Windows while a proxy is set (rules EG6 and XP14).
pub const PROXY_CERTIFICATES: &str = "While a proxy is set, a certificate that was revoked is not noticed, and a site whose server leaves out its intermediate certificate does not load. A root certificate that a workplace installed still works.";

/// Shown while a proxy is set: a downloaded file that the person opens is another program's
/// (issue #1664).
pub const PROXY_OPENED_DOWNLOADS: &str =
    "Programs that open a download do not use the browser's proxy.";

/// Under "The system's proxy settings" where a proxy can be used for one kind of address only, as
/// where only `http_proxy` is set.
pub const SYSTEM_ONLY: &str = "Your system's proxy {server} can be used only for {only} addresses. Nothing is sent to {other} addresses, so those pages will not load.";

/// The link to the privacy policy of a search engine, and what a screen reader calls it.
pub const POLICY: &str = "Privacy policy";
/// The button of an engine's row that opens what is said of it, and the mark of the one in use.
pub const DETAILS: &str = "Details";
pub const DETAILS_NAME: &str = "Details of {engine}";
pub const IN_USE: &str = "In use";
pub const POLICY_NAME: &str = "Privacy policy of {engine}";
/// The list of engines is empty until the owner decides which engine the browser starts with.
pub const ENGINE_NONE: &str = "No search engine is chosen yet.";
/// The file of the settings is there and could not be read (follow-up 18 of the specification).
pub const PROFILE_UNREADABLE: &str = "The file of your settings could not be read, so the usual values are in use. The file has been left as it is, and a change you make now lasts only until the browser is closed.";
/// The window keeps nothing: it was asked to (`--no-profile`), or it has no folder.
pub const PROFILE_NONE: &str =
    "This window keeps nothing, so a change you make here lasts only until it is closed.";
/// The folder where the data would be kept cannot be made or written.
pub const DATA_CANNOT_WRITE: &str = "This browser cannot write to the folder {folder}, so this window keeps nothing: all of it is gone when the window closes.";
/// The folder was written by a newer version.
pub const DATA_NEWER: &str = "The folder {folder} was written by a newer version of this browser. It is left as it is, and this window keeps nothing.";
/// Another window has the folder and did not take the address.
pub const DATA_IN_USE: &str =
    "Another window of this browser is using the folder {folder}, so this window keeps nothing.";
/// The system names no folder for the account.
pub const DATA_NO_PLACE: &str =
    "The system names no folder for this account, so this window keeps nothing.";
/// Where the folder would be shown, where there is none.
pub const DATA_NOWHERE: &str = "Nowhere: nothing is kept";
/// The button that opens the folder.
pub const DATA_OPEN: &str = "Open the folder";
/// The settings file could not be written.
pub const PROFILE_NOT_WRITTEN: &str = "The settings could not be written to the profile folder, so this change lasts only until the browser is closed.";
/// The window was started with no lists, so no blocker runs and the switch has nothing to turn
/// on (rule EE10: a page must not say what the browser does not do).
pub const BLOCKER_NOT_STARTED: &str = "This browser was started without the blocking lists, so it blocks nothing, whatever the switch says.";
/// The name of the page for the tab, and the address (rule EL1).
pub const ADDRESS: &str = "about:settings";

/// Puts a value in place of each `{name}` of a text. A name that is not given stays as it is.
pub fn fill(text: &str, values: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        match after.find('}') {
            Some(end) => {
                let name = &after[..end];
                match values.iter().find(|(key, _)| *key == name) {
                    Some((_, value)) => out.push_str(value),
                    None => {
                        out.push('{');
                        out.push_str(name);
                        out.push('}');
                    },
                }
                rest = &after[end + 1..];
            },
            None => {
                out.push_str(&rest[start..]);
                rest = "";
            },
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_in_braces_is_filled_and_an_unknown_one_stays() {
        assert_eq!(
            fill(
                "{n} settings match \"{text}\".",
                &[("n", "4"), ("text", "ip")]
            ),
            "4 settings match \"ip\"."
        );
        assert_eq!(fill("Version {version}", &[]), "Version {version}");
        assert_eq!(fill("no braces", &[("a", "b")]), "no braces");
        assert_eq!(fill("open {", &[]), "open {");
    }
}
