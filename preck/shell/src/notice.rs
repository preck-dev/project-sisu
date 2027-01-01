// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the window says when a site does not work: a page of its own for a load that failed, the
//! certificate warning, the page that asks before a page is opened without encryption, and the
//! line under the toolbar (sections 4 to 7 and 12 of `docs/design/ux/broken-site.md`).
//!
//! The rules themselves are in `broken/`. This file puts them to use for one tab: it says which
//! page of ours the engine's page for a failed load is replaced by, what is on it and in what
//! order Tab visits it, what a press of each button does, and which line is under the toolbar.
//! It is plain data with no window and no engine in it (`notice_view.rs` draws it, `access.rs`
//! describes it, `app.rs` carries out what a press asks), so its tests need neither.
//!
//! **What is left out, and why.** There is no public list of sites that are known not to work
//! yet, so no page offers to open one. The report page opens in the same tab, as the window has
//! one tab (see `report_page.rs`). The engine offers the window no way to add an
//! exception for one host (section 16), so the certificate warning has no button that goes on
//! ([`GO_ON_POSSIBLE`]). `connections.https_only` and the ten seconds of NH2 do not exist, so a
//! page that asks is shown only for a name typed with no scheme, after a load that failed.

use url::Url;

use crate::broken::failure::{self, Facts, Kind, kind_from_words, port_of};
use crate::broken::line::{self, Event};
use crate::broken::memory::Memory;
use crate::broken::report::REPORT_PAGE_EXISTS;
use crate::broken::warning::{
    self, CertificateInput, HostClass, Item, Met, Reason, Why, certificate_warning, host_class,
};
use crate::page::{LoadFailure, LoadFailureKind, PageState, ProxyAsk, Secret};
use crate::strings::{broken as words, settings as settings_words};
use crate::window_kind::WindowKind;

/// Whether the certificate warning can offer to go on. It cannot: Servo's embedding API gives the
/// window no way to accept the certificate of one host for the length of a run (section 16 of the
/// specification), and the engine's own button for it, "Allow certificate temporarily", is
/// hidden behind the window's page and reached by no key. So the warning has no button that goes
/// on, and not the sentence that introduces one (NC4's safe side).
pub const GO_ON_POSSIBLE: bool = false;

/// What a button of a page of ours does.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Action {
    /// "Try again": asks for the same address again, as Reload does (NP3).
    TryAgain,
    /// "Go back": returns to the page before; in a tab with none, shows the new tab page.
    GoBack,
    /// "Details": opens and closes the engine's own words, in place (NK3).
    Details,
    /// "More": opens and closes the rest of the certificate warning, in place (NK3).
    More,
    /// "Open http://{host} without encryption", on the page that asks.
    OpenWithoutEncryption(String),
    /// "Open {host} anyway", on the certificate warning. Never offered while
    /// [`GO_ON_POSSIBLE`] is false; a press does nothing.
    OpenAnyway(String),
    /// "Report this site", while the report page exists ([`REPORT_PAGE_EXISTS`]): a press opens it
    /// in this tab, with the host of the page it is about.
    Report,
    /// "Open settings", on the page of a load that the proxy made fail: Settings at the proxy.
    OpenSettings,
    /// The field for the proxy's password, on the page that asks for it (XP9). It is a stop of
    /// the page as the buttons are; a press does nothing, and Enter in it is [`Self::UsePassword`].
    PasswordField,
    /// "Use this password": the load is asked for again, with what was typed.
    UsePassword,
}

impl Action {
    /// The words on the button, which are also its name for an assistive tool (NA1).
    pub fn words(&self) -> String {
        match self {
            Action::TryAgain => words::FAIL_TRY.to_owned(),
            Action::GoBack => words::CERT_BACK.to_owned(),
            Action::Details => words::FAIL_DETAILS.to_owned(),
            Action::More => words::CERT_MORE.to_owned(),
            Action::OpenWithoutEncryption(host) => {
                warning::Button::GoOnWithoutEncryption(host.clone()).words()
            },
            Action::OpenAnyway(host) => warning::Button::GoOn(host.clone()).words(),
            Action::Report => words::FAIL_REPORT.to_owned(),
            Action::OpenSettings => settings_words::OPEN_SETTINGS.to_owned(),
            Action::PasswordField => settings_words::PASSWORD_FIELD.to_owned(),
            Action::UsePassword => settings_words::PASSWORD_YES.to_owned(),
        }
    }

    /// Whether the button opens and closes what is under the buttons.
    pub fn is_toggle(&self) -> bool {
        matches!(self, Action::Details | Action::More)
    }
}

/// Which of the pages of ours it is.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Which {
    /// A page for a load that failed (section 5).
    Failure(Kind),
    /// The certificate warning (section 6).
    Certificate,
    /// The page that asks before a page is opened without encryption (section 7).
    Ask,
    /// The page for a system that cannot lock a content process down (`--sandbox`).
    NoLockdown,
    /// The page for a content process that could not be started.
    NoProcess,
    /// The page for a private window that could not be opened.
    NoPrivateSession,
    /// A load that the proxy made fail (`docs/design/proxy.md`, section 6).
    Proxy,
}

/// A page of ours, as the window shows it and describes it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Screen {
    pub which: Which,
    /// Names the trouble and the host. It is also the tab's title and the window's (NA5), but for
    /// a page whose process ended ([`Screen::title`]).
    pub heading: String,
    /// The sentences above the buttons, in order: what happened and what to try, or the lines of
    /// a warning.
    pub sentences: Vec<String>,
    /// Every button, in the order of Tab (NK2). The first has the keyboard when the page appears.
    pub buttons: Vec<Action>,
    /// What stands under the buttons while "Details" or "More" is open: the engine's own words
    /// and the rest of the warning, as plain text that can be read and selected (NP5).
    pub under: Vec<String>,
    /// Whether "Details" or "More" is open.
    pub open: bool,
}

impl Screen {
    /// Whether the page is the one for a page whose process ended.
    pub fn is_crash(&self) -> bool {
        self.which == Which::Failure(Kind::Crash)
    }

    /// The title that the page gives the tab and the window (NA5): its heading. A page whose
    /// process ended gives none, and the tab keeps the name it had.
    pub fn title(&self) -> Option<&str> {
        (!self.is_crash()).then_some(self.heading.as_str())
    }

    /// Every sentence of the page, for the description that a screen reader is given (NA2).
    pub fn description(&self) -> String {
        self.sentences.join(" ")
    }

    /// The description of the button that opens and closes what is under the buttons: what is
    /// under them, once they are open (NA, table of section 13).
    pub fn toggle_description(&self) -> Option<String> {
        (self.open && !self.under.is_empty()).then(|| self.under.join(" "))
    }

    /// Where the keyboard is when the page appears (NK2): the first button, and the page itself
    /// where there is none.
    pub fn first_stop(&self) -> Option<usize> {
        (!self.buttons.is_empty()).then_some(0)
    }
}

/// The page of ours that stands in the place of the engine's page for this failure, if the
/// failure is of the page that is on screen.
///
/// `typed_bare` says that the address was typed with no scheme, so that the window added
/// `https://` itself (NH2); `memory` is what the person agreed to; `open` is whether "Details" or
/// "More" is open.
pub fn screen_for(failure: &LoadFailure, typed_bare: bool, memory: &Memory, open: bool) -> Screen {
    screen_in(WindowKind::Ordinary, failure, typed_bare, memory, open)
}

/// [`screen_for`] in a window of this kind.
pub fn screen_in(
    window: WindowKind,
    failure: &LoadFailure,
    typed_bare: bool,
    memory: &Memory,
    open: bool,
) -> Screen {
    let url = Url::parse(&failure.address).ok();
    let host = url
        .as_ref()
        .and_then(Url::host_str)
        .unwrap_or_default()
        .to_ascii_lowercase();
    let scheme = url.as_ref().map_or("", Url::scheme);
    match failure.kind {
        LoadFailureKind::Error => {
            let kind = kind_from_words(&failure.reason, scheme);
            let asked = typed_bare &&
                scheme == "https" &&
                !host.is_empty() &&
                host_class(&host) == HostClass::Public &&
                !memory.has_agreed(window, &host);
            if asked {
                // NH2, NH6: a name typed with no scheme, tried with encryption first, that no
                // one answered. The ten seconds of NH2 are not here (the engine's own time-out
                // stands in for them).
                let met = if kind == Kind::Handshake {
                    Met::CutOff
                } else {
                    Met::NoAnswer
                };
                let page = warning::ask_page(&host, Why::Typed, met, window);
                return from_warning(Which::Ask, &page, &page, false);
            }
            let page = failure::page(
                kind,
                &Facts {
                    host,
                    port: port_of(&failure.address),
                    engine_said: Some(failure.reason.clone()),
                    status: None,
                },
            );
            let buttons: Vec<Action> = page
                .buttons
                .iter()
                .filter_map(|button| match button {
                    failure::Button::TryAgain => Some(Action::TryAgain),
                    failure::Button::Report => REPORT_PAGE_EXISTS.then_some(Action::Report),
                    failure::Button::Details => Some(Action::Details),
                })
                .collect();
            Screen {
                which: Which::Failure(page.kind),
                heading: page.heading.clone(),
                sentences: vec![page.happened.clone(), page.to_try.clone()],
                under: if open { page.details } else { Vec::new() },
                // "Details" is there only where the engine said something, and it is then the
                // only button that opens anything.
                open: open && buttons.contains(&Action::Details),
                buttons,
            }
        },
        LoadFailureKind::Certificate => {
            // The engine says nothing of what was wrong with the certificate but its own words,
            // so the reason is "other" and there is no certificate to describe (NC6, section 16).
            let input = |open| CertificateInput {
                host: host.clone(),
                reason: Reason::Other,
                certificate: None,
                today: String::new(),
                always_encrypted: false,
                open,
                engine_said: Some(failure.reason.clone()),
                window,
            };
            let closed = certificate_warning(&input(false));
            let full = certificate_warning(&input(true));
            from_warning(Which::Certificate, &closed, &full, open)
        },
    }
}

/// The page of ours for a page whose process ended, at `address`: "This page stopped working".
/// It has no "Details".
fn crash_screen(address: &str) -> Screen {
    let host = Url::parse(address)
        .ok()
        .and_then(|url| url.host_str().map(str::to_ascii_lowercase))
        .unwrap_or_default();
    let page = failure::page(
        Kind::Crash,
        &Facts {
            host,
            ..Facts::default()
        },
    );
    Screen {
        which: Which::Failure(Kind::Crash),
        heading: page.heading,
        sentences: vec![page.happened, page.to_try],
        buttons: page
            .buttons
            .iter()
            .filter_map(|button| match button {
                failure::Button::TryAgain => Some(Action::TryAgain),
                failure::Button::Report => REPORT_PAGE_EXISTS.then_some(Action::Report),
                failure::Button::Details => None,
            })
            .collect(),
        under: Vec::new(),
        open: false,
    }
}

/// The page of ours for a system that cannot lock a content process down. It has no button:
/// nothing that can be pressed here changes what the system offers.
fn no_lockdown_screen() -> Screen {
    Screen {
        which: Which::NoLockdown,
        heading: words::NO_LOCKDOWN_H.to_owned(),
        sentences: vec![
            words::NO_LOCKDOWN_B.to_owned(),
            words::NO_LOCKDOWN_T.to_owned(),
        ],
        buttons: Vec::new(),
        under: Vec::new(),
        open: false,
    }
}

/// The page of ours for a content process that could not be started. It has no button: trying
/// again is likely to fail in the same way, and the site is not to be reported.
fn no_process_screen() -> Screen {
    Screen {
        which: Which::NoProcess,
        heading: words::NO_PROCESS_H.to_owned(),
        sentences: vec![
            words::NO_PROCESS_B.to_owned(),
            words::NO_PROCESS_T.to_owned(),
        ],
        buttons: Vec::new(),
        under: Vec::new(),
        open: false,
    }
}

/// The page of ours for a private window that the engine refused to open. It has no button: the
/// engine has no view here that could be loaded again.
fn no_private_session_screen() -> Screen {
    Screen {
        which: Which::NoPrivateSession,
        heading: words::NO_PRIVATE_H.to_owned(),
        sentences: vec![
            words::NO_PRIVATE_B.to_owned(),
            words::NO_PRIVATE_T.to_owned(),
        ],
        buttons: Vec::new(),
        under: Vec::new(),
        open: false,
    }
}

/// What the settings say of the proxy, as far as the words of a failed load differ by it.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ProxyChoice {
    #[default]
    Other,
    /// "The system's proxy settings".
    System,
    /// The settings cannot be read, and no value is chosen.
    Unreadable,
}

/// The engine's words that begin every refusal of its door (`components/net/door.rs`).
const REFUSED: &str = "Nothing was sent, because ";

/// What a person is told of a load that the proxy made fail (section 6 of the design), by the
/// engine's words for it; `None` for a failure that is not the proxy's.
pub fn proxy_sentence(reason: &str, choice: ProxyChoice) -> Option<&'static str> {
    // A site that asks the proxy's password of a forwarded request gets this one.
    if reason.contains("The proxy asks for a user name and password") {
        return Some(settings_words::PROXY_REFUSED);
    }
    let why = &reason[reason.find(REFUSED)? + REFUSED.len()..];
    let says = |start: &str| why.starts_with(start);
    Some(if says("a file on another computer") {
        return None;
    } else if says("an .onion name") {
        settings_words::ONION_NO_PROXY
    } else if says("the proxy did not accept") {
        settings_words::PROXY_REFUSED
    } else if says("the proxy did not answer") || says("the proxy could not be reached") {
        settings_words::PROXY_DOWN
    } else {
        match choice {
            ProxyChoice::Unreadable => settings_words::PROXY_UNREADABLE,
            ProxyChoice::System => settings_words::SYSTEM_UNREADABLE,
            ProxyChoice::Other => settings_words::PROXY_BAD,
        }
    })
}

/// The page of ours for a load that the proxy made fail, if this failure is one.
fn proxy_screen(
    failure: &LoadFailure,
    choice: ProxyChoice,
    asks: Option<&ProxyAsk>,
    open: bool,
) -> Option<Screen> {
    if failure.kind != LoadFailureKind::Error {
        return None;
    }
    let sentence = proxy_sentence(&failure.reason, choice)?;
    let mut sentences = vec![sentence.to_owned()];
    let mut buttons = vec![Action::TryAgain, Action::OpenSettings, Action::Details];
    // The question, where the proxy refused for want of a password. The sentence of a refusal
    // stays above it only when a password was tried.
    if let Some(asks) = asks.filter(|_| sentence == settings_words::PROXY_REFUSED) {
        if !asks.refused {
            sentences.clear();
        }
        sentences.push(settings_words::PASSWORD_QUESTION.replace("{user}", &asks.user));
        buttons.splice(..1, [Action::PasswordField, Action::UsePassword]);
    }
    Some(Screen {
        which: Which::Proxy,
        heading: settings_words::PROXY_PAGE_HEADING.to_owned(),
        sentences,
        under: if open {
            vec![failure.reason.clone()]
        } else {
            Vec::new()
        },
        open,
        buttons,
    })
}

/// The page of ours for a warning. `closed` is the warning as it opens, `full` the same with
/// "More" open: what stands under "More" is taken from the second, and "More" is left out when
/// there is nothing under it.
fn from_warning(
    which: Which,
    closed: &warning::Warning,
    full: &warning::Warning,
    open: bool,
) -> Screen {
    let kept = |button: &warning::Button| -> Option<Action> {
        match button {
            warning::Button::GoBack => Some(Action::GoBack),
            warning::Button::TryAgain => Some(Action::TryAgain),
            warning::Button::More => Some(Action::More),
            warning::Button::Report => REPORT_PAGE_EXISTS.then_some(Action::Report),
            warning::Button::GoOn(host) => GO_ON_POSSIBLE.then(|| Action::OpenAnyway(host.clone())),
            warning::Button::GoOnWithoutEncryption(host) => {
                Some(Action::OpenWithoutEncryption(host.clone()))
            },
        }
    };
    // A sentence that introduces a button stands in front of it, and goes with it when the
    // button is not offered.
    let mut under: Vec<String> = Vec::new();
    let mut pending: Option<String> = None;
    for item in &full.items {
        match item {
            Item::Line(line) => under.extend(pending.replace(line.clone())),
            Item::Button(button) => {
                let introduction = pending.take();
                if kept(button).is_some() {
                    under.extend(introduction);
                }
            },
        }
    }
    under.extend(pending);
    // The buttons that do not stand under "More" are the ones of the closed warning; the ones
    // that do, `kept` found none of, so far.
    let buttons: Vec<Action> = full
        .buttons
        .iter()
        .filter_map(kept)
        .filter(|action| *action != Action::More || !under.is_empty() || which == Which::Ask)
        .collect();
    let toggles = buttons.contains(&Action::More);
    Screen {
        which,
        heading: closed.heading.clone(),
        sentences: closed.lines.clone(),
        buttons,
        under: if open && toggles { under } else { Vec::new() },
        open: open && toggles,
    }
}

/// The address with `https:` in front of it, as the window made it from a name typed with no
/// scheme (rule S8 of the address field): the typed text had no scheme of its own, and the
/// address is `https:`.
pub fn is_typed_bare(typed: &str, url: &Url) -> bool {
    url.scheme() == "https" && !typed.trim().to_ascii_lowercase().starts_with("https:")
}

/// The address with `http:` in the place of `https:`, with its host, port, path and query as
/// they were (NH4: `http://{host}` and the path).
fn without_encryption(url: &Url) -> Url {
    let mut plain = url.clone();
    // Both schemes are special, so the change is allowed.
    let _ = plain.set_scheme("http");
    plain
}

/// The line under the toolbar, as the window draws and describes it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Row {
    pub sentence: String,
    pub buttons: Vec<line::Button>,
    /// Whether "Copy the address" was pressed: the line then says "Copied." (NM9).
    pub copied: bool,
}

impl Row {
    /// What the line says as a status text after "Copy the address" was pressed.
    pub fn status(&self) -> Option<&'static str> {
        self.copied.then_some(words::LINE_COPIED)
    }
}

/// What a press asks the window to do.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Pressed {
    Nothing,
    /// Ask the engine for the same address again.
    TryAgain,
    /// Go back, or show the new tab page where there is nowhere to go.
    GoBack,
    /// Load this address.
    Load(Url),
    /// Open the report page, about the site of the page of ours that is on screen (NR1).
    Report,
    /// Open Settings at the choice of the proxy.
    OpenSettings,
    /// Ask the engine for the same address again, and give the proxy this password.
    UsePassword(Secret),
}

/// What a press of a button of the line asks the window to do.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum LinePressed {
    Nothing,
    /// Put this address on the clipboard.
    Copy(String),
    /// The line was closed: the keyboard goes to the page (NK5).
    Closed,
}

/// What the window keeps for a tab about its document: what the engine told of it, whether
/// "Details" or "More" is open (in memory only, never written). A tab that is not shown keeps its
/// own ([`State::swap_page`]).
#[derive(Debug, Default)]
pub struct PageNotice {
    /// What the engine said of the document on screen, for the line (NM7, NM8). Cleared when the
    /// tab shows another document (NM5).
    events: Vec<Event>,
    /// "Details" or "More" is open (NK3). Nothing opens by itself.
    open: bool,
    /// "Copy the address" was pressed on the line that is shown.
    copied: bool,
    /// The address, as the window made it, of a name that was typed with no scheme.
    bare: Option<String>,
    /// What stands in the field for the proxy's password. In memory only (XP9).
    password: Secret,
    /// The address and [`PageState::failure_read`] of a failure whose page asked when the name
    /// was given up: that page goes on asking for as long as that failure is the one there is.
    asked: Option<(String, u64)>,
}

impl PageNotice {
    /// The tab was sent to an address that the browser cannot open (NM8): said to a tab that is
    /// not shown too, so that its line is there when it is.
    pub fn sent_to(&mut self, address: String) {
        self.events.push(Event::SentTo(address));
    }

    /// A new document started in the tab (NM5): what the engine said of the last one is
    /// forgotten, and nothing is open. See [`State::document_started`].
    pub fn document_started(&mut self, on_start_page: bool) {
        self.open = false;
        self.copied = false;
        self.password = Secret::default();
        if !on_start_page {
            self.events.clear();
        }
    }
}

/// What the window keeps about this: what was closed and agreed to (in memory only, never
/// written), which is the window's, and what is known of the document of the tab that is shown.
#[derive(Debug, Default)]
pub struct State {
    memory: Memory,
    /// The tab that is shown.
    page: PageNotice,
    /// What the settings say of the proxy, for the words of a load that it made fail.
    proxy: ProxyChoice,
    /// The kind of the window.
    window: WindowKind,
}

impl State {
    /// Says what kind of window this is.
    pub fn set_window(&mut self, window: WindowKind) {
        self.window = window;
    }

    /// The choice of the proxy was read or changed.
    pub fn set_proxy(&mut self, proxy: ProxyChoice) {
        self.proxy = proxy;
    }

    /// The page of another tab is shown: what was kept for the tab that was shown is taken out
    /// and returned, and what the other tab kept is put in its place. What was closed and agreed
    /// to is the window's, and stays.
    pub fn swap_page(&mut self, mut other: PageNotice) -> PageNotice {
        std::mem::swap(&mut self.page, &mut other);
        other
    }

    /// The tab was sent to an address that the browser cannot open (NM8).
    pub fn sent_to(&mut self, address: String) {
        self.page.sent_to(address);
    }

    /// The tab shows another document (NM5): what the engine said of the last one is forgotten,
    /// and nothing is open. `on_start_page` is for a tab that shows one of the window's own
    /// pages, whose events (the address the window was started with, NM8) were not caused by a
    /// document.
    pub fn document_started(&mut self, on_start_page: bool) {
        self.page.document_started(on_start_page);
    }

    /// Takes an address typed in the field, as parsed. Says whether it was typed with no
    /// scheme, for the page that asks, and loads `http:` straight away for a host that the
    /// person agreed to open without encryption in this kind of window (NH4). Returns the
    /// address to load. `page` is what the tab shows now.
    pub fn typed(&mut self, typed: &str, url: Url, page: &PageState) -> Url {
        self.page.events.clear();
        self.document_started(false);
        self.give_up_bare(page);
        if !is_typed_bare(typed, &url) {
            return url;
        }
        let host = url.host_str().unwrap_or_default().to_ascii_lowercase();
        if host_class(&host) != HostClass::Public {
            return url;
        }
        if self.memory.has_agreed(self.window, &host) {
            return without_encryption(&url);
        }
        self.page.bare = Some(url.to_string());
        url
    }

    /// Another address takes the place of the name that was typed bare. The page that asks
    /// about it stays until the next page has something to show, and is to stay the same.
    fn give_up_bare(&mut self, page: &PageState) {
        let bare = self.page.bare.take();
        if let Some(failure) = &page.failure &&
            bare.as_ref() == Some(&failure.address)
        {
            self.page.asked = bare.map(|address| (address, page.failure_read));
        }
    }

    /// The page of ours for the engine's page: the one for a page whose process ended, or the one
    /// for a load that failed. The engine side keeps the failure until the next page has
    /// something to show, which can be after that page's address is known.
    pub fn screen(&self, page: &PageState) -> Option<Screen> {
        // The engine's reason is what the crash left behind, which is for no page (NR12).
        if page.no_lockdown {
            return Some(no_lockdown_screen());
        }
        if page.no_private_session {
            return Some(no_private_session_screen());
        }
        if page.no_process {
            return Some(no_process_screen());
        }
        if page.crashed.is_some() {
            return Some(crash_screen(page.url.as_deref().unwrap_or_default()));
        }
        let failure = page.failure.as_ref()?;
        // Before everything else: a load that the proxy made fail never offers another way.
        if let Some(screen) = proxy_screen(
            failure,
            self.proxy,
            page.proxy_asks.as_ref(),
            self.page.open,
        ) {
            return Some(screen);
        }
        // What was agreed to since is about the next load, not about this page. A later
        // failure of the same address, as of one typed with `https://`, is another one (NH1).
        if let Some((address, read)) = &self.page.asked &&
            *address == failure.address &&
            *read == page.failure_read
        {
            return Some(screen_in(
                self.window,
                failure,
                true,
                &Memory::default(),
                self.page.open,
            ));
        }
        let typed_bare = self.page.bare.as_deref() == Some(failure.address.as_str());
        Some(screen_in(
            self.window,
            failure,
            typed_bare,
            &self.memory,
            self.page.open,
        ))
    }

    /// Presses the button with this number on `screen`, which is the page of ours for `page`.
    pub fn press(&mut self, screen: &Screen, index: usize, page: &PageState) -> Pressed {
        let Some(action) = screen.buttons.get(index) else {
            return Pressed::Nothing;
        };
        match action {
            Action::TryAgain => Pressed::TryAgain,
            Action::GoBack => Pressed::GoBack,
            Action::Details | Action::More => {
                self.page.open = !self.page.open;
                Pressed::Nothing
            },
            Action::OpenWithoutEncryption(host) => {
                let failed = page.failure.as_ref();
                let Some(url) = failed.and_then(|failure| Url::parse(&failure.address).ok()) else {
                    return Pressed::Nothing;
                };
                self.memory.agree_without_encryption(self.window, host);
                self.give_up_bare(page);
                self.document_started(false);
                Pressed::Load(without_encryption(&url))
            },
            Action::Report => Pressed::Report,
            Action::OpenSettings => Pressed::OpenSettings,
            Action::UsePassword => Pressed::UsePassword(std::mem::take(&mut self.page.password)),
            Action::PasswordField | Action::OpenAnyway(_) => Pressed::Nothing,
        }
    }

    /// What stands in the field for the proxy's password.
    pub fn password(&self) -> &str {
        &self.page.password.0
    }

    /// The field for the proxy's password was written in.
    pub fn type_password(&mut self, password: Secret) {
        self.page.password = password;
    }

    /// The line that is shown for a page of the site `host`, if there is one (NM4).
    fn line(&self, host: &str) -> Option<line::Line> {
        line::line_shown(
            host,
            &self.page.events,
            &line::copy_of(&line::LIST_COPY),
            &self.memory,
            self.window,
        )
    }

    /// What the line under the toolbar says and offers.
    pub fn row(&self, host: &str) -> Option<Row> {
        self.line(host).map(|line| Row {
            sentence: line.sentence,
            buttons: line.buttons,
            copied: self.page.copied,
        })
    }

    /// Presses the button with this number on the line.
    pub fn press_line(&mut self, host: &str, index: usize) -> LinePressed {
        let Some(line) = self.line(host) else {
            return LinePressed::Nothing;
        };
        match line.buttons.get(index) {
            Some(line::Button::Copy) => match line.copies {
                Some(address) => {
                    self.page.copied = true;
                    LinePressed::Copy(address)
                },
                None => LinePressed::Nothing,
            },
            Some(line::Button::Close) => {
                line::close_line(&mut self.memory, self.window, host, &line);
                self.page.copied = false;
                LinePressed::Closed
            },
            None => LinePressed::Nothing,
        }
    }

    /// Closes the line that is shown, as Escape does while the keyboard is in it (NK5).
    pub fn close_line(&mut self, host: &str) -> bool {
        let Some(line) = self.line(host) else {
            return false;
        };
        line::close_line(&mut self.memory, self.window, host, &line);
        self.page.copied = false;
        true
    }
}

#[cfg(test)]
mod tests {
    /// The engine's words for each way its door refuses, read from its own source, so that a
    /// change of them cannot leave a failed load of the proxy unrecognised.
    #[test]
    fn a_load_that_the_proxy_made_fail_says_so_and_offers_the_settings() {
        use super::*;
        let door = include_str!("../../../components/net/door.rs");
        for (words_of_door, choice, sentence) in [
            (
                "the proxy could not be reached",
                ProxyChoice::Other,
                Some(settings_words::PROXY_DOWN),
            ),
            (
                "the proxy did not answer in time",
                ProxyChoice::System,
                Some(settings_words::PROXY_DOWN),
            ),
            (
                "the proxy did not accept the user name and password",
                ProxyChoice::Other,
                Some(settings_words::PROXY_REFUSED),
            ),
            (
                "the address of the proxy that is set cannot be read",
                ProxyChoice::Other,
                Some(settings_words::PROXY_BAD),
            ),
            (
                "the system names a proxy, but none for this kind of address",
                ProxyChoice::System,
                Some(settings_words::SYSTEM_UNREADABLE),
            ),
            (
                "the proxy setting says to send nothing",
                ProxyChoice::Unreadable,
                Some(settings_words::PROXY_UNREADABLE),
            ),
            (
                "an .onion name is never looked up",
                ProxyChoice::Other,
                Some(settings_words::ONION_NO_PROXY),
            ),
            ("a file on another computer", ProxyChoice::Other, None),
        ] {
            assert!(door.contains(words_of_door), "{words_of_door}");
            let failure = LoadFailure {
                kind: LoadFailureKind::Error,
                address: "https://example.org/".to_owned(),
                reason: format!("{REFUSED}{words_of_door}."),
            };
            let screen = proxy_screen(&failure, choice, None, false);
            assert_eq!(
                screen.as_ref().map(|screen| screen.sentences[0].as_str()),
                sentence,
                "{words_of_door}"
            );
            if let Some(screen) = screen {
                assert_eq!(
                    screen.buttons,
                    [Action::TryAgain, Action::OpenSettings, Action::Details]
                );
            }
        }
        assert_eq!(
            proxy_sentence("error sending request", ProxyChoice::Other),
            None
        );
    }

    use super::*;
    use crate::broken::keys::{self, Screen as Keys};

    fn error(address: &str, reason: &str) -> LoadFailure {
        LoadFailure {
            kind: LoadFailureKind::Error,
            reason: reason.to_owned(),
            address: address.to_owned(),
        }
    }

    fn certificate(address: &str) -> LoadFailure {
        LoadFailure {
            kind: LoadFailureKind::Certificate,
            reason: "invalid peer certificate: Expired".to_owned(),
            address: address.to_owned(),
        }
    }

    const CONNECT: &str = "client error (Connect)";

    fn words_of(screen: &Screen) -> Vec<String> {
        screen.buttons.iter().map(Action::words).collect()
    }

    #[test]
    fn the_proxys_refusal_asks_for_the_password_and_keeps_it_from_the_screen() {
        let address = "https://example.org/";
        let reason =
            "Nothing was sent, because the proxy did not accept the user name and password.";
        let mut page = page_at(address, Some(error(address, reason)));
        let mut state = State::default();
        let screen = state.screen(&page).expect("a page of ours");
        assert_eq!(words_of(&screen), ["Try again", "Open settings", "Details"]);

        page.proxy_asks = Some(ProxyAsk {
            proxy: url::Url::parse("http://ana@proxy.invalid/").unwrap(),
            user: "ana".to_owned(),
            refused: false,
        });
        let screen = state.screen(&page).expect("a page of ours");
        assert_eq!(screen.sentences, ["The proxy asks for a password for ana."]);
        assert_eq!(
            words_of(&screen),
            ["Password", "Use this password", "Open settings", "Details"]
        );

        state.type_password(Secret("hunter2".to_owned()));
        assert!(!format!("{state:?}").contains("hunter2"));
        assert!(!format!("{:?}", state.screen(&page)).contains("hunter2"));
        assert_eq!(state.press(&screen, 0, &page), Pressed::Nothing);
        assert_eq!(state.password(), "hunter2");
        assert_eq!(
            state.press(&screen, 1, &page),
            Pressed::UsePassword(Secret("hunter2".to_owned()))
        );
        assert_eq!(state.password(), "");

        page.proxy_asks = Some(ProxyAsk {
            proxy: url::Url::parse("http://ana@proxy.invalid/").unwrap(),
            user: "ana".to_owned(),
            refused: true,
        });
        let screen = state.screen(&page).expect("a page of ours");
        assert_eq!(screen.sentences.len(), 2, "{screen:?}");

        // Another failure of the proxy's asks for nothing.
        let reason = "Nothing was sent, because the proxy could not be reached.";
        page.failure = Some(error(address, reason));
        let screen = state.screen(&page).expect("a page of ours");
        assert_eq!(words_of(&screen), ["Try again", "Open settings", "Details"]);
    }

    fn page_at(address: &str, failure: Option<LoadFailure>) -> PageState {
        PageState {
            url: Some(address.to_owned()),
            title: Some("Error loading page".to_owned()),
            failure,
            ..PageState::default()
        }
    }

    #[test]
    fn a_page_whose_process_ended_has_the_page_for_a_crash_and_no_title_of_it() {
        let mut state = State::default();
        // The crash takes the place of what else is known of the page, and says nothing of what
        // it left behind.
        let mut page = page_at(
            "https://example.org/form",
            Some(error("https://example.org/form", CONNECT)),
        );
        page.crashed = Some("what the crash left".to_owned());
        let screen = state.screen(&page).expect("a page of ours");
        assert_eq!(screen.which, Which::Failure(Kind::Crash));
        assert_eq!(screen.heading, "This page stopped working");
        assert_eq!(words_of(&screen), ["Try again", "Report this site"]);
        assert!(screen.under.is_empty());
        assert!(!format!("{screen:?}").contains("what the crash left"));
        assert_eq!(screen.first_stop(), Some(0));
        // The tab keeps the name it had.
        assert_eq!(screen.title(), None);
        assert_eq!(state.press(&screen, 0, &page), Pressed::TryAgain);

        // Another failure's page gives its heading.
        page.crashed = None;
        let failed = state.screen(&page).expect("a page of ours");
        assert!(!failed.is_crash());
        assert_eq!(failed.title(), Some(failed.heading.as_str()));
    }

    #[test]
    fn a_system_that_cannot_lock_a_page_down_has_a_page_that_says_why_and_what_to_do() {
        let state = State::default();
        let mut page = page_at("https://example.org/", None);
        page.crashed = Some("why no process was started".to_owned());
        page.no_lockdown = true;
        let screen = state.screen(&page).expect("a page of ours");
        assert_eq!(screen.which, Which::NoLockdown);
        assert_eq!(
            screen.title(),
            Some("Pages cannot be locked down on this system")
        );
        assert!(
            screen
                .description()
                .contains("neither a user namespace nor Landlock")
        );
        assert!(screen.description().contains("start it without --sandbox"));
        assert!(screen.buttons.is_empty());
        assert_eq!(screen.first_stop(), None);
    }

    #[test]
    fn a_failed_load_of_an_unknown_kind_has_try_again_and_details() {
        let screen = screen_for(
            &error("https://example.org/", CONNECT),
            false,
            &Memory::default(),
            false,
        );
        assert_eq!(screen.which, Which::Failure(Kind::Unknown));
        assert_eq!(screen.heading, "This page could not be loaded");
        // "Report this site" stands after "Try again" (NP4) and before "Details".
        assert_eq!(
            words_of(&screen),
            ["Try again", "Report this site", "Details"]
        );
        assert_eq!(screen.sentences.len(), 2);
        assert!(screen.under.is_empty());
        assert_eq!(screen.first_stop(), Some(0));
    }

    #[test]
    fn details_shows_the_engines_own_words_under_the_buttons() {
        let failure = error("https://example.org/", CONNECT);
        let closed = screen_for(&failure, false, &Memory::default(), false);
        let open = screen_for(&failure, false, &Memory::default(), true);
        assert!(closed.under.is_empty());
        assert!(!closed.open);
        assert!(open.open);
        assert_eq!(
            open.under,
            [
                "What the browser's engine reported, in its own words:".to_owned(),
                CONNECT.to_owned()
            ]
        );
        // The buttons stay where they were, so that focus stays on "Details" (NK3).
        assert_eq!(words_of(&closed), words_of(&open));
        assert_eq!(
            open.toggle_description().as_deref(),
            Some("What the browser's engine reported, in its own words: client error (Connect)")
        );
        assert_eq!(closed.toggle_description(), None);
    }

    #[test]
    fn the_page_for_a_port_has_no_try_again() {
        let screen = screen_for(
            &error("http://127.0.0.1:25/", "Request attempted on bad port"),
            false,
            &Memory::default(),
            false,
        );
        assert_eq!(screen.which, Which::Failure(Kind::Port));
        assert_eq!(screen.heading, "This address cannot be opened");
        assert!(screen.sentences[0].contains(":25"));
        assert_eq!(words_of(&screen), ["Details"]);
    }

    #[test]
    fn a_page_with_no_button_has_the_keyboard_itself() {
        // A reason of spaces says nothing, so "Details" is not there (NP5); the page for a
        // port then has no button at all.
        let screen = screen_for(
            &error("http://127.0.0.1:25/", "Request attempted on bad port"),
            false,
            &Memory::default(),
            false,
        );
        let mut empty = screen;
        empty.buttons.clear();
        assert_eq!(empty.first_stop(), None);
    }

    #[test]
    fn a_file_that_cannot_be_opened_offers_try_again_only() {
        let screen = screen_for(
            &error(
                "file:///no/such.html",
                "No such file or directory (os error 2)",
            ),
            false,
            &Memory::default(),
            false,
        );
        assert_eq!(screen.which, Which::Failure(Kind::File));
        assert_eq!(words_of(&screen)[0], "Try again");
    }

    #[test]
    fn no_page_offers_a_way_past_a_certificate() {
        let memory = Memory::default();
        let mut screens = Vec::new();
        for reason in [
            CONNECT,
            "Too many redirects",
            "Decompression error",
            "Request attempted on bad port",
            "something the engine made up",
        ] {
            for open in [false, true] {
                for bare in [false, true] {
                    screens.push(screen_for(
                        &error("https://example.org/", reason),
                        bare,
                        &memory,
                        open,
                    ));
                }
            }
        }
        for open in [false, true] {
            for address in ["https://example.org/", "https://127.0.0.1:8443/"] {
                screens.push(screen_for(&certificate(address), false, &memory, open));
                screens.push(screen_for(&certificate(address), true, &memory, open));
            }
        }
        assert!(screens.len() > 20);
        for screen in screens {
            for button in &screen.buttons {
                assert!(!matches!(button, Action::OpenAnyway(_)), "{screen:?}");
                assert!(!button.words().contains("anyway"), "{screen:?}");
            }
            for sentence in screen.under.iter().chain(&screen.sentences) {
                // The sentences of a page's own "what to try" name the report as the
                // specification has them. Under "More" the warning says when to report; no
                // page says that a certificate may be accepted, because it cannot be.
                if matches!(screen.which, Which::Certificate | Which::Ask) {
                    assert!(!sentence.contains("accepts this certificate"), "{sentence}");
                }
            }
            assert_eq!(screen.open, !screen.under.is_empty(), "{screen:?}");
        }
    }

    #[test]
    fn the_certificate_warning_opens_with_go_back_and_more_opens_the_engines_words() {
        let failure = certificate("https://expired.example/");
        let closed = screen_for(&failure, false, &Memory::default(), false);
        assert_eq!(closed.which, Which::Certificate);
        assert_eq!(
            closed.heading,
            "This browser could not check that this is really expired.example"
        );
        assert_eq!(closed.sentences.len(), 3);
        assert_eq!(closed.sentences[1], "Its certificate was refused.");
        assert_eq!(
            words_of(&closed),
            ["Go back", "Try again", "More", "Report this site"]
        );
        assert!(closed.under.is_empty());
        let open = screen_for(&failure, false, &Memory::default(), true);
        assert_eq!(
            words_of(&open),
            ["Go back", "Try again", "More", "Report this site"]
        );
        assert!(open.open);
        assert_eq!(
            open.under,
            [
                "What the browser's engine reported, in its own words:".to_owned(),
                "invalid peer certificate: Expired".to_owned(),
                "If expired.example opens without a warning in another browser on this computer, report the site.".to_owned()
            ]
        );
    }

    #[test]
    fn a_certificate_failure_after_a_bare_name_stays_the_certificate_warning() {
        let screen = screen_for(
            &certificate("https://expired.example/"),
            true,
            &Memory::default(),
            false,
        );
        assert_eq!(screen.which, Which::Certificate);
    }

    #[test]
    fn a_bare_name_that_nobody_answered_gets_the_page_that_asks() {
        let failure = error("https://nothing.example/", CONNECT);
        let screen = screen_for(&failure, true, &Memory::default(), false);
        assert_eq!(screen.which, Which::Ask);
        assert_eq!(
            screen.heading,
            "nothing.example could not be reached with encryption"
        );
        assert_eq!(
            words_of(&screen),
            [
                "Go back",
                "Try again",
                "Open http://nothing.example without encryption",
                "Report this site"
            ]
        );
        assert_eq!(screen.sentences.len(), 4);
        assert!(screen.sentences[1].contains("You typed no http:// or https://"));
        assert!(screen.under.is_empty());
        // Typed with a scheme, it is the page for a load that failed.
        let not_bare = screen_for(&failure, false, &Memory::default(), false);
        assert_eq!(not_bare.which, Which::Failure(Kind::Unknown));
    }

    #[test]
    fn a_connection_cut_off_during_the_handshake_is_named_and_offers_no_more() {
        let cut = error(
            "https://nothing.example/",
            "Connection cut off while encryption was being set up",
        );
        let asked = screen_for(&cut, true, &Memory::default(), false);
        assert_eq!(asked.which, Which::Ask);
        assert_eq!(
            asked.sentences[0],
            "This browser asked for https://nothing.example, and the connection was cut off \
             while encryption was being set up. Someone on the network may be blocking it."
        );
        // The buttons are those of a host that did not answer (NH7), and no others.
        let silent = screen_for(
            &error("https://nothing.example/", CONNECT),
            true,
            &Memory::default(),
            false,
        );
        assert_eq!(asked.buttons, silent.buttons);
        // Typed with a scheme, nothing without encryption is offered (NH1).
        let typed = screen_for(&cut, false, &Memory::default(), false);
        assert_eq!(typed.which, Which::Failure(Kind::Handshake));
        assert_eq!(
            words_of(&typed),
            ["Try again", "Report this site", "Details"]
        );
    }

    #[test]
    fn a_host_that_was_agreed_to_is_not_asked_about_again() {
        let mut memory = Memory::default();
        memory.agree_without_encryption(WindowKind::Ordinary, "nothing.example");
        let screen = screen_for(
            &error("https://nothing.example/", CONNECT),
            true,
            &memory,
            false,
        );
        assert_eq!(screen.which, Which::Failure(Kind::Unknown));
    }

    #[test]
    fn a_local_host_is_never_asked_about() {
        for address in [
            "https://localhost:8443/",
            "https://192.168.1.2/",
            "https://printer/",
        ] {
            let screen = screen_for(&error(address, CONNECT), true, &Memory::default(), false);
            assert_eq!(screen.which, Which::Failure(Kind::Unknown), "{address}");
        }
    }

    #[test]
    fn a_name_typed_with_no_scheme_is_told_from_one_typed_with_it() {
        let https = Url::parse("https://example.org/").unwrap();
        assert!(is_typed_bare("example.org", &https));
        assert!(is_typed_bare(" www.example.org/a/b ", &https));
        assert!(is_typed_bare("example.org:8443/x", &https));
        assert!(!is_typed_bare("https://example.org/", &https));
        assert!(!is_typed_bare("HTTPS://example.org", &https));
        let http = Url::parse("http://localhost:3000/").unwrap();
        assert!(!is_typed_bare("localhost:3000", &http));
        assert!(!is_typed_bare("http://example.org", &http));
    }

    /// The engine side says how long a failure holds (`engine.rs`): its page is shown also when
    /// the address is the next page's already, which has nothing to show yet (issue #1467).
    #[test]
    fn the_page_stays_while_the_tab_has_the_next_address() {
        let state = State::default();
        let failure = error("https://example.org/", CONNECT);
        for address in ["https://example.org/", "https://example.com/"] {
            assert!(
                state
                    .screen(&page_at(address, Some(failure.clone())))
                    .is_some(),
                "{address}"
            );
        }
        assert!(
            state
                .screen(&page_at("https://example.org/", None))
                .is_none()
        );
    }

    #[test]
    fn a_name_typed_bare_is_asked_about_and_agreed_to() {
        let mut state = State::default();
        let url = Url::parse("https://nothing.example/a/b?c=d").unwrap();
        let loaded = state.typed(
            "nothing.example/a/b?c=d",
            url.clone(),
            &PageState::default(),
        );
        assert_eq!(loaded, url);
        let failure = error(url.as_str(), CONNECT);
        let page = page_at(url.as_str(), Some(failure));
        let screen = state.screen(&page).expect("a page");
        assert_eq!(screen.which, Which::Ask);
        // Pressing the third button loads http:// with the path, and remembers the answer.
        let pressed = state.press(&screen, 2, &page);
        assert_eq!(
            pressed,
            Pressed::Load(Url::parse("http://nothing.example/a/b?c=d").unwrap())
        );
        // A later bare name for the host is loaded with http: straight away (NH4).
        let again = state.typed(
            "nothing.example",
            Url::parse("https://nothing.example/").unwrap(),
            &PageState::default(),
        );
        assert_eq!(again.as_str(), "http://nothing.example/");
        // Another host is still tried with encryption.
        let other = state.typed(
            "other.example",
            Url::parse("https://other.example/").unwrap(),
            &PageState::default(),
        );
        assert_eq!(other.as_str(), "https://other.example/");
    }

    /// The page that asks stays while the next page loads, so it must not turn into another
    /// (issue #1467).
    #[test]
    fn the_page_that_asks_goes_on_asking_until_another_failure() {
        let address = "https://nothing.example/";
        let url = Url::parse(address).unwrap();
        let mut page = page_at(address, Some(error(address, CONNECT)));
        page.failure_read = 1;
        let which = |state: &State, page: &PageState| state.screen(page).expect("a page").which;

        // "Open without encryption" agrees to the host and loads http:.
        let mut state = State::default();
        state.typed("nothing.example", url.clone(), &PageState::default());
        let screen = state.screen(&page).expect("a page");
        state.press(&screen, 2, &page);
        assert_eq!(which(&state, &page), Which::Ask);

        // Another address is typed over it, and then one more.
        let mut state = State::default();
        state.typed("nothing.example", url.clone(), &PageState::default());
        let other = Url::parse("https://other.example/").unwrap();
        state.typed("other.example", other.clone(), &page);
        state.typed("https://other.example/", other, &page);
        assert_eq!(which(&state, &page), Which::Ask);

        // The same address, typed with its scheme, fails later: that one does not ask (NH1).
        state.typed(address, url, &page);
        assert_eq!(which(&state, &page), Which::Ask);
        page.failure_read = 2;
        assert_eq!(which(&state, &page), Which::Failure(Kind::Unknown));
    }

    #[test]
    fn a_local_name_typed_bare_is_not_marked() {
        let mut state = State::default();
        let url = Url::parse("http://localhost:3000/").unwrap();
        assert_eq!(
            state.typed("localhost:3000", url.clone(), &PageState::default()),
            url
        );
        assert!(state.page.bare.is_none());
        let https = Url::parse("https://printer/").unwrap();
        assert_eq!(
            state.typed("printer", https.clone(), &PageState::default()),
            https
        );
        assert!(state.page.bare.is_none());
    }

    #[test]
    fn the_buttons_do_what_they_say() {
        let mut state = State::default();
        let failure = error("https://example.org/", CONNECT);
        let page = page_at("https://example.org/", Some(failure));
        let screen = state.screen(&page).expect("a page");
        assert_eq!(state.press(&screen, 0, &page), Pressed::TryAgain);
        // "Report this site" asks the window for the report page.
        assert_eq!(state.press(&screen, 1, &page), Pressed::Report);
        // "Details" opens and closes in place: nothing is asked of the window.
        assert_eq!(state.press(&screen, 2, &page), Pressed::Nothing);
        assert!(state.screen(&page).expect("a page").open);
        assert_eq!(state.press(&screen, 2, &page), Pressed::Nothing);
        assert!(!state.screen(&page).expect("a page").open);
        // A button that is not there does nothing.
        assert_eq!(state.press(&screen, 7, &page), Pressed::Nothing);

        let warning = certificate("https://expired.example/");
        let page = page_at("https://expired.example/", Some(warning));
        let screen = state.screen(&page).expect("a page");
        assert_eq!(state.press(&screen, 0, &page), Pressed::GoBack);
        assert_eq!(state.press(&screen, 1, &page), Pressed::TryAgain);
        assert_eq!(state.press(&screen, 2, &page), Pressed::Nothing);
        assert!(state.screen(&page).expect("a page").open);
    }

    #[test]
    fn a_new_document_closes_what_was_open_and_forgets_what_the_engine_said() {
        let mut state = State::default();
        let failure = error("https://example.org/", CONNECT);
        let page = page_at("https://example.org/", Some(failure));
        let screen = state.screen(&page).expect("a page");
        state.press(&screen, 2, &page);
        state.sent_to("mailto:ana@example.org".to_owned());
        assert!(state.row("example.org").is_some());
        state.document_started(false);
        assert!(!state.screen(&page).expect("a page").open);
        assert!(state.row("example.org").is_none());
    }

    #[test]
    fn the_stops_are_the_ones_of_section_12_2() {
        // "A page for a load that failed" and the warnings: the stops that exist, which are the
        // table's but for the one that goes past a certificate.
        let failure = screen_for(
            &error("https://example.org/", "Decompression error"),
            false,
            &Memory::default(),
            false,
        );
        let model = Keys::Failure(failure::page(
            Kind::Unreadable,
            &Facts {
                host: "example.org".to_owned(),
                engine_said: Some("Decompression error".to_owned()),
                ..Facts::default()
            },
        ));
        let expected: Vec<String> = keys::Screen::stops(&model, false);
        assert_eq!(words_of(&failure), expected);

        let certificate = screen_for(
            &certificate("https://example.org/"),
            false,
            &Memory::default(),
            true,
        );
        let model = Keys::Certificate {
            host: "example.org".to_owned(),
            always_encrypted: false,
        };
        let expected: Vec<String> = model
            .stops(true)
            .into_iter()
            .filter(|stop| !stop.ends_with("anyway"))
            .collect();
        assert_eq!(words_of(&certificate), expected);

        let ask = screen_for(
            &error("https://example.org/", CONNECT),
            true,
            &Memory::default(),
            false,
        );
        let model = Keys::Ask {
            host: "example.org".to_owned(),
        };
        let expected: Vec<String> = model.stops(false);
        assert_eq!(words_of(&ask), expected);
    }

    #[test]
    fn the_line_for_a_kind_of_address_copies_and_closes() {
        let mut state = State::default();
        state.sent_to("mailto:ana@example.org".to_owned());
        let row = state.row("example.org").expect("a line");
        assert_eq!(row.sentence, "This browser cannot open mailto addresses.");
        assert_eq!(row.buttons, [line::Button::Copy, line::Button::Close]);
        assert_eq!(row.status(), None);
        assert_eq!(
            state.press_line("example.org", 0),
            LinePressed::Copy("mailto:ana@example.org".to_owned())
        );
        let row = state.row("example.org").expect("a line");
        assert_eq!(row.status(), Some("Copied."));
        // Closing shows the next line, and a closed line stays closed on that site (NM6).
        state.sent_to("tel:112".to_owned());
        assert_eq!(state.press_line("example.org", 1), LinePressed::Closed);
        let row = state.row("example.org").expect("the next line");
        assert_eq!(row.sentence, "This browser cannot open tel addresses.");
        assert_eq!(row.status(), None);
        assert!(state.close_line("example.org"));
        assert!(state.row("example.org").is_none());
        assert!(!state.close_line("example.org"));
        // The same kind of address sent to again, on that site, does not bring the line back.
        state.sent_to("mailto:other@example.org".to_owned());
        assert!(state.row("example.org").is_none());
        // Another site has it.
        assert!(state.row("example.com").is_some());
    }

    #[test]
    fn the_line_for_the_address_the_window_started_with_stays_on_the_new_tab_page() {
        let mut state = State::default();
        state.sent_to("ftp://files.example/a.zip".to_owned());
        // The engine's blank page starts a document under the new tab page: nothing is lost.
        state.document_started(true);
        let row = state.row("").expect("a line");
        assert_eq!(row.sentence, "This browser cannot open ftp addresses.");
        assert_eq!(
            state.press_line("", 0),
            LinePressed::Copy("ftp://files.example/a.zip".to_owned())
        );
        // An address typed (or a page shown) is another document.
        state.document_started(false);
        assert!(state.row("").is_none());
    }

    #[test]
    fn no_line_without_an_event_and_no_press_of_a_button_that_is_not_there() {
        let mut state = State::default();
        assert!(state.row("example.org").is_none());
        assert_eq!(state.press_line("example.org", 0), LinePressed::Nothing);
        state.sent_to("https://example.org/".to_owned());
        // An address that the browser can open is not an event for a line.
        assert!(state.row("example.org").is_none());
        state.sent_to("mailto:ana@example.org".to_owned());
        assert_eq!(state.press_line("example.org", 5), LinePressed::Nothing);
    }
}
