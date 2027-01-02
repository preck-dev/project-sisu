// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What belongs to the program, which is one profile, and not to a window (rules WN2 and WN3 of
//! `docs/design/ux/windows.md`): the settings, bookmarks, history, answers to sites, downloads,
//! zoom by site, the sites where blocking is off and the count of what was blocked.
//!
//! [`Program`] is handles: a clone of it reads and writes the same, so that no window holds a
//! copy of what a file of the profile says. [`App::window`] makes a window over it. The engine
//! is still the window's.

use std::cell::Cell;

use super::open_tabs::OpenTabs;
use super::*;
use crate::bookmarks::model::Bookmarks;
use crate::history::model::History;
use crate::permission::Answers;
use crate::sites::kept::Kept as Sites;
use crate::zoom::Memory as ZoomMemory;

#[derive(Clone)]
pub(super) struct Program {
    /// The profile folder, if there is one.
    pub(super) folder: Option<PathBuf>,
    /// What this copy of the browser is; each window has a clone.
    pub(super) context: SettingsContext,
    /// The settings, which hold the answers as written and the tabs of last time.
    pub(super) loaded: Rc<RefCell<Loaded>>,
    pub(super) bookmarks: Rc<RefCell<Bookmarks>>,
    pub(super) bookmarks_unreadable: Option<String>,
    pub(super) history: Rc<RefCell<History>>,
    pub(super) history_unreadable: Option<String>,
    /// What sites were answered.
    pub(super) answers: Answers,
    pub(super) downloads: Rc<RefCell<Downloads>>,
    /// The zoom of sites; [`ZoomMemory::another`] is a window's.
    pub(super) zoom: Rc<ZoomMemory>,
    /// The choices of blocking; [`SiteState::another`] is a window's.
    pub(super) site: Rc<SiteState>,
    pub(super) blocked_days: Rc<RefCell<BlockedDays>>,
    /// The pinned and removed sites of the new tab page, and their icons.
    pub(super) sites: Rc<RefCell<Sites>>,
    pub(super) blocker_failed: Option<Arc<AtomicBool>>,
    /// How many windows there are, and how many of them are private.
    windows: Rc<Cell<usize>>,
    private_windows: Rc<Cell<usize>>,
    /// How many private sessions there have been: the running or last one's number.
    private_sessions: Rc<Cell<u64>>,
    /// How many there have been: the last one's number.
    opened: Rc<Cell<u64>>,
    /// The tabs that each of them holds, for the files of the tabs.
    pub(super) open_tabs: Rc<RefCell<OpenTabs>>,
}

impl Program {
    /// Reads the profile and starts the content blocker. Also returns what the engine is to be
    /// given of the blocker.
    pub(super) fn open(options: &Options) -> (Program, Option<Hook>) {
        let (hook, site, blocker_failed) = start_blocker(options);
        let mut context = settings_window::context();
        context.system.named = crate::engine::system_proxy();
        let mut loaded = settings_window::load(
            options.profile.as_deref(),
            settings_window::fixed_file_beside_the_program().as_deref(),
            &site.off_sites(),
        );
        // A run that keeps nothing has the mode of the first-run screen for itself alone.
        if options.profile.is_none() &&
            let Some(mode) = options.mode
        {
            loaded.profile = loaded.profile.in_mode(mode);
        }
        let downloads_folder = options
            .downloads_folder
            .clone()
            .or_else(|| settings_window::downloads_folder(&loaded.profile, &context));
        let downloads_ask = settings_window::asks_where_to_save(&loaded.profile, &context);
        let bookmarks_store = options.profile.as_deref().map(BookmarkStore::new);
        let bookmarks = bookmarks::open(bookmarks_store.as_ref());
        let history_store = options.profile.as_deref().map(HistoryStore::new);
        let history = history::open(history_store.as_ref());
        let counts_blocked = settings_window::counts_blocked(&loaded.profile, &context);
        let program = Program {
            folder: options.profile.clone(),
            context,
            loaded: Rc::new(RefCell::new(loaded)),
            bookmarks: bookmarks.bookmarks,
            bookmarks_unreadable: bookmarks.unreadable,
            history: history.history,
            history_unreadable: history.unreadable,
            answers: Answers::default(),
            downloads: Rc::new(RefCell::new(Downloads::new(
                options.profile.as_deref(),
                downloads_folder,
                downloads_ask,
                Arc::new(wake),
            ))),
            zoom: Rc::new(zoom::ZoomState::read(options.profile.as_deref())),
            site: Rc::new(site),
            blocked_days: Rc::new(RefCell::new(BlockedDays::open(
                options.profile.as_deref(),
                counts_blocked,
            ))),
            sites: Rc::new(RefCell::new(Sites::open(options.profile.as_deref()))),
            blocker_failed,
            windows: Rc::default(),
            private_windows: Rc::default(),
            private_sessions: Rc::default(),
            opened: Rc::default(),
            open_tabs: Rc::default(),
        };
        (program, hook)
    }

    /// A window is new. Answers its number, which no other window of this run has.
    pub(super) fn open_window(&self, kind: WindowKind) -> u64 {
        self.windows.set(self.windows.get() + 1);
        if kind.is_private() {
            // A new session. It starts with no choices for blocking, also when those of the
            // session before it are still kept for late requests (rule PV4).
            if self.private_windows.get() == 0 {
                self.private_sessions.set(self.private_sessions.get() + 1);
                self.site.forget_private();
            }
            self.private_windows.set(self.private_windows.get() + 1);
            crate::crash::private_windows(self.private_windows.get());
        }
        self.opened.set(self.opened.get() + 1);
        self.opened.get()
    }

    pub(super) fn private_windows(&self) -> usize {
        self.private_windows.get()
    }

    /// The number of the private session that runs, or ran last.
    pub(super) fn private_session(&self) -> u64 {
        self.private_sessions.get()
    }

    /// The time for the late requests of the private session `session` is over: its choices for
    /// blocking are forgotten (rule PV4). A timer of an earlier session does nothing.
    pub(super) fn private_time_is_up(&self, session: u64) {
        if session == self.private_sessions.get() {
            self.site.forget_private();
        }
    }

    pub(super) fn ordinary_windows(&self) -> usize {
        self.windows
            .get()
            .saturating_sub(self.private_windows.get())
    }

    /// Whether a window of this kind that goes now is the last private one.
    pub(super) fn is_last_private(&self, kind: WindowKind) -> bool {
        kind.is_private() && self.private_windows.get() <= 1
    }

    /// A window is gone. Answers whether it was the last.
    pub(super) fn close_window(&self, kind: WindowKind) -> bool {
        if kind.is_private() {
            self.private_windows
                .set(self.private_windows.get().saturating_sub(1));
            crate::crash::private_windows(self.private_windows.get());
        }
        self.windows.set(self.windows.get().saturating_sub(1));
        self.windows.get() == 0
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::bookmarks::page::Stop;
    use crate::download::{Entry, State as DownloadState};
    use crate::download_list::PRIVATE_IDS;
    use crate::permission::world::GUARD_MS;
    use crate::permission::{Feature, Kind, Remembered};
    use crate::settings::profile::change;
    use crate::tab::Visited;

    const PAGE: &str = "https://example.org/a";
    const OTHER: &str = "https://example.com/b";
    const FILE: &str = "file:///nowhere/page.html";

    /// Two windows of one profile.
    fn two_windows(folder: &Path) -> (App, App) {
        let system = look::System {
            dark: false,
            contrast: None,
        };
        let options = Options {
            profile: Some(folder.to_owned()),
            ..Options::default()
        };
        let (first, _) = App::without_engine(options, system);
        let second = App::window(first.program.clone(), Options::default(), system);
        (first, second)
    }

    fn show(app: &mut App, address: &str) {
        let tab = app.tabs.active_mut();
        tab.content = Content::Web;
        tab.address = address.to_owned();
        tab.page.url = Some(address.to_owned());
    }

    fn set(app: &mut App, id: &str, value: &str) {
        let profile = change(&app.context, &app.loaded.borrow().profile, id, value).after;
        app.apply_profile(&profile);
    }

    fn in_force(app: &App, id: &str) -> String {
        app.loaded.borrow().profile.in_force(&app.context, id)
    }

    #[test]
    fn two_windows_share_one_profile() {
        let folder = tempfile::tempdir().expect("a folder");
        let (mut a, mut b) = two_windows(folder.path());

        // A bookmark made in one is in the other, and neither writes over the other's.
        show(&mut a, PAGE);
        let _ = a.bookmark_this_page();
        assert!(b.bookmarks.kept_at(PAGE).is_some());
        show(&mut b, OTHER);
        let _ = b.bookmark_this_page();
        let kept = BookmarkStore::new(folder.path()).open().bookmarks;
        assert_eq!(kept.count(), 2);

        // History, the same.
        let visit = |url: &str| {
            vec![Visited::Visit {
                url: url.to_owned(),
                title: None,
            }]
        };
        a.note_visits(visit(PAGE));
        assert!(b.history.history.borrow().get(PAGE).is_some());
        b.note_visits(visit(OTHER));
        let kept = HistoryStore::new(folder.path()).open().history;
        assert_eq!(kept.len(), 2);

        // A setting.
        assert_ne!(in_force(&b, "startup.open"), "last_tabs");
        set(&mut a, "startup.open", "last_tabs");
        assert_eq!(in_force(&b, "startup.open"), "last_tabs");

        // An answer to a site. The question is the window's alone.
        for app in [&mut a, &mut b] {
            let _ = app.permissions.show(Some(PAGE));
        }
        a.permissions.click_on_page();
        let _ = a.permissions.request(Feature::Geolocation);
        assert!(a.permissions.question().is_some());
        assert!(b.permissions.question().is_none());
        // Past the half second in which a press is dropped (rule PQ10).
        a.permissions.hold_clock();
        a.permissions.release_clock(GUARD_MS);
        let _ = a.permissions.press(PermissionAnswer::Block);
        a.keep_permissions();
        assert_eq!(
            b.permissions.remembered(Kind::Location),
            Some(Remembered::Block)
        );
        b.permissions.remove(Kind::Location);
        b.keep_permissions();
        assert_eq!(a.permissions.remembered(Kind::Location), None);
        assert!(a.loaded.borrow().profile.lists.answers.is_empty());

        // A question that was closed three times in one is not asked again in the other.
        let _ = a.permissions.show(Some(OTHER));
        a.permissions.click_on_page();
        for _ in 0..3 {
            // Another host and back: a new document, which may ask again.
            let _ = a.permissions.show(Some("https://example.net/"));
            let _ = a.permissions.show(Some(OTHER));
            a.permissions.click_on_page();
            let _ = a.permissions.request(Feature::Geolocation);
            assert!(a.permissions.question().is_some());
            let _ = a.permissions.dismiss();
        }
        let _ = b.permissions.show(Some(OTHER));
        b.permissions.click_on_page();
        let _ = b.permissions.request(Feature::Geolocation);
        assert!(b.permissions.question().is_none());

        // A site where blocking is off.
        let off = BTreeSet::from(["example.org".to_owned()]);
        a.site.set_off_sites(off.clone());
        assert_eq!(*b.site.off_sites(), off);

        // Zoom belongs to the site. A page with no host is zoomed for its tab, and the first tab
        // of each window has the same number.
        show(&mut a, PAGE);
        show(&mut b, PAGE);
        assert!(b.zoom_indicator().is_none());
        let _ = a.run_zoom_command(Command::ZoomIn);
        assert_eq!(a.zoom_indicator(), b.zoom_indicator());
        assert!(b.zoom_indicator().is_some());
        show(&mut a, FILE);
        show(&mut b, FILE);
        assert_eq!(a.tabs.active().id, b.tabs.active().id);
        let _ = a.run_zoom_command(Command::ZoomIn);
        assert!(a.zoom_indicator().is_some());
        assert!(b.zoom_indicator().is_none());

        // The list of downloads.
        a.downloads.borrow_mut().list.add(Entry {
            id: 0,
            name: "a.zip".to_owned(),
            folder: folder.path().to_string_lossy().into_owned(),
            url: "https://example.org/a.zip".to_owned(),
            ask_url: String::new(),
            host: "example.org".to_owned(),
            state: DownloadState::Finished,
            received: 0,
            total: None,
            accepts_ranges: false,
            validator: None,
            referrer: None,
            repeatable: true,
            started: 0,
        });
        assert_eq!(b.downloads.borrow().list.len(), 1);

        // The count of what was blocked is one.
        assert!(Rc::ptr_eq(&a.blocked_days, &b.blocked_days));
    }

    #[test]
    fn what_a_window_looks_at_is_its_own() {
        let folder = tempfile::tempdir().expect("a folder");
        let (mut a, b) = two_windows(folder.path());
        a.bookmarks.text("rust");
        a.bookmarks.focus = Stop::NewFolder;
        a.history.search = "rust".to_owned();
        a.downloads_search = "rust".to_owned();
        a.focus = Focus::Address;
        assert_eq!(a.bookmarks.search, "rust");
        assert_eq!(b.bookmarks.search, "");
        assert_eq!(b.bookmarks.focus, Stop::Search);
        assert_eq!(b.history.search, "");
        assert_eq!(b.downloads_search, "");
        assert_ne!(b.focus, Focus::Address);
    }

    /// Rule WN3: find that is open in one window is not open in the other.
    #[test]
    fn find_open_in_one_window_is_not_open_in_the_other() {
        let folder = tempfile::tempdir().expect("a folder");
        let (mut a, b) = two_windows(folder.path());
        // Without an engine the command does nothing, so the bar is opened as it does.
        show(&mut a, PAGE);
        let _ = a.find.bar.open();
        let _ = a.set_focus(Focus::Find);
        assert!(a.access_state().find.is_some());
        assert!(b.access_state().find.is_none());
        assert_eq!(a.focus, Focus::Find);
        assert_ne!(b.focus, Focus::Find);
    }

    /// Rule WN8: the file holds the tabs of every window that is open, whichever wrote last; a
    /// window that is put away leaves it.
    #[test]
    fn the_file_of_the_tabs_holds_every_open_window() {
        let folder = tempfile::tempdir().expect("a folder");
        let (mut a, mut b) = two_windows(folder.path());
        set(&mut a, "startup.open", "last_tabs");
        let kept = |app: &App| {
            let store = app.loaded.borrow();
            let store = store.store.as_ref().expect("a folder");
            store
                .last_tabs()
                .iter()
                .map(|window| window.addresses())
                .collect::<Vec<_>>()
        };
        show(&mut a, PAGE);
        a.remember_tabs();
        show(&mut b, OTHER);
        b.remember_tabs();
        assert_eq!(kept(&a), [[PAGE], [OTHER]]);
        // The first writes again, and the second is still there, after it.
        show(&mut a, FILE);
        a.remember_tabs();
        assert_eq!(kept(&a), [[FILE], [OTHER]]);
        b.put_tabs_away();
        drop(b);
        assert_eq!(kept(&a), [[FILE]]);
    }

    /// A start whose engine failed shows none of the tabs of last time, and writes nothing
    /// over them.
    #[test]
    fn a_start_without_an_engine_keeps_the_file_of_the_tabs() {
        let folder = tempfile::tempdir().expect("a folder");
        let (mut a, mut b) = two_windows(folder.path());
        set(&mut a, "startup.open", "last_tabs");
        show(&mut a, PAGE);
        a.remember_tabs();
        show(&mut b, OTHER);
        b.remember_tabs();
        let written = || {
            let store = crate::settings::store::Store::new(folder.path());
            format!("{:?}", store.last_tabs())
        };
        let kept = written();
        assert!(kept.contains(PAGE) && kept.contains(OTHER), "{}", written());

        a.problem = Some("no engine".to_owned());
        show(&mut a, FILE);
        a.remember_tabs();
        assert_eq!(written(), kept);
    }

    /// Rule WN2: a setting that one window changed is done by the other too, not only kept.
    #[test]
    fn the_other_window_does_what_a_changed_setting_says() {
        let folder = tempfile::tempdir().expect("a folder");
        let (mut a, mut b) = two_windows(folder.path());
        assert!(b.history.keeping);
        let was = b.text_scale;
        set(&mut a, "history.keep", "off");
        set(&mut a, "appearance.text_size", "150");
        let _ = b.update(Message::Gone(0));
        assert!(!b.history.keeping);
        assert_ne!(b.text_scale, was);
        assert_eq!(b.text_scale, a.text_scale);
    }

    /// What a download says for a screen reader is said in the window that it was begun in,
    /// also when another window looks first. Once that window is closed, another says it.
    #[test]
    fn a_download_is_announced_in_its_window() {
        let folder = tempfile::tempdir().expect("a folder");
        let (mut a, mut b) = two_windows(folder.path());
        let downloads = a.downloads.clone();
        let say = |window: u64| {
            let mut downloads = downloads.borrow_mut();
            downloads.belongs_to(1, window);
            downloads.say(1, "a.zip finished");
        };

        say(b.number);
        a.pump_downloads();
        assert_eq!(a.downloads_said, None);
        b.pump_downloads();
        assert_eq!(b.downloads_said.as_deref(), Some("a.zip finished"));

        say(b.number);
        drop(b);
        a.pump_downloads();
        assert_eq!(a.downloads_said.as_deref(), Some("a.zip finished"));
    }

    /// A private download whose window is closed is announced in another private window, and
    /// never in an ordinary one: the words name the file.
    #[test]
    fn a_private_download_is_never_announced_in_an_ordinary_window() {
        let folder = tempfile::tempdir().expect("a folder");
        let (mut ordinary, _other) = two_windows(folder.path());
        let private_window = || {
            let system = look::System {
                dark: false,
                contrast: None,
            };
            let program = ordinary.program.clone();
            App::window_as(program, Options::default(), system, WindowKind::Private)
        };
        let owner = private_window();
        let mut left = private_window();
        {
            let mut downloads = ordinary.downloads.borrow_mut();
            downloads.belongs_to(PRIVATE_IDS, owner.number);
            downloads.say(PRIVATE_IDS, "secret.zip finished");
        }
        drop(owner);
        ordinary.pump_downloads();
        assert_eq!(ordinary.downloads_said, None);
        left.pump_downloads();
        assert_eq!(left.downloads_said.as_deref(), Some("secret.zip finished"));
    }

    /// Rule WN4: a permission question is announced in the tree of its window and in no other.
    #[test]
    fn a_permission_question_is_in_the_tree_of_its_window() {
        let folder = tempfile::tempdir().expect("a folder");
        let (mut a, mut b) = two_windows(folder.path());
        for app in [&mut a, &mut b] {
            show(app, PAGE);
            let _ = app.permissions.show(Some(PAGE));
        }
        b.permissions.click_on_page();
        let _ = b.permissions.request(Feature::Geolocation);
        assert!(a.access_state().question.is_none());
        assert!(b.access_state().question.is_some());
    }

    /// The window that "New window" opens has one tab on the new tab page, the keyboard in the
    /// address field and the size of the window it was asked from (rule WN1).
    #[test]
    fn a_new_window_is_one_new_tab_of_the_same_size() {
        let folder = tempfile::tempdir().expect("a folder");
        let (mut a, _) = two_windows(folder.path());
        show(&mut a, PAGE);
        a.window_width = 900.0;
        a.window_height = 700.0;
        let _ = a.run(Command::NewWindow);
        assert_eq!(a.wants_window, Some(WindowKind::Ordinary));
        let (new, _) = a.another(WindowKind::Ordinary);
        assert_eq!(new.tabs.len(), 1);
        assert_eq!(new.tabs.active().content, Content::Start(StartPage::NewTab));
        assert_eq!(new.focus, Focus::Address);
        assert_eq!(new.options.size, (900, 700));
        assert_eq!(new.wants_window, None);
    }

    /// Both keys open a private window, from either kind of window, and "New window" opens an
    /// ordinary one from a private window (rule WN9).
    #[test]
    fn each_command_opens_its_kind_of_window() {
        let folder = tempfile::tempdir().expect("a folder");
        let (mut ordinary, _) = two_windows(folder.path());
        for key in ['n', 'p'] {
            let _ = ordinary.update(Message::Key(crate::commands::Shortcut {
                ctrl: true,
                alt: false,
                shift: true,
                key: crate::commands::Key::Char(key),
            }));
            assert_eq!(
                ordinary.wants_window.take(),
                Some(WindowKind::Private),
                "Ctrl+Shift+{key}"
            );
        }
        let (mut private, _) = ordinary.another(WindowKind::Private);
        assert_eq!(private.title(), "Private window");
        assert_eq!(private.tabs.len(), 1);
        assert_eq!(private.focus, Focus::Address);
        assert_eq!(ordinary.program.ordinary_windows(), 1);
        let _ = private.run(Command::NewPrivateWindow);
        assert_eq!(private.wants_window.take(), Some(WindowKind::Private));
        let _ = private.run(Command::NewWindow);
        assert_eq!(private.wants_window, Some(WindowKind::Ordinary));
        assert_eq!(
            private.another(WindowKind::Ordinary).0.kind,
            WindowKind::Ordinary
        );
    }

    /// What a second start hands over goes to an ordinary window, never a private one (rule
    /// WN10).
    #[test]
    fn a_second_start_never_opens_in_a_private_window() {
        let folder = tempfile::tempdir().expect("a folder");
        let inbox = folder.path().join("inbox");
        std::fs::create_dir_all(&inbox).expect("made");
        let hand_over = |name: &str| {
            std::fs::write(inbox.join(format!("{name}.open")), "").expect("written");
        };
        let waiting = || std::fs::read_dir(&inbox).expect("a folder").count();
        let options = Options {
            profile: Some(folder.path().to_owned()),
            takes_second_starts: true,
            ..Options::default()
        };
        let system = || look::System {
            dark: false,
            contrast: None,
        };
        let private_alone = || {
            let (ordinary, _) = App::without_engine(options.clone(), system());
            App::window_as(
                ordinary.program.clone(),
                options.clone(),
                system(),
                WindowKind::Private,
            )
        };

        // Without an engine no window opens a tab, so what is still waiting in the inbox says
        // who took the requests.
        //
        // A private window alone takes nothing and asks for an ordinary window.
        let mut private = private_alone();
        assert_eq!(private.program.ordinary_windows(), 0);
        hand_over("1");
        hand_over("2");
        let _ = private.take_second_starts();
        assert_eq!(waiting(), 2);
        assert_eq!(private.wants_window.take(), Some(WindowKind::Ordinary));

        // That window takes both.
        let (mut ordinary, _) = private.another(WindowKind::Ordinary);
        let _ = ordinary.open_handed_over(folder.path());
        assert_eq!(waiting(), 0);

        // With an ordinary window there, the private one leaves the request to it.
        hand_over("3");
        let _ = private.take_second_starts();
        assert_eq!(waiting(), 1);
        assert_eq!(private.wants_window, None);
        let _ = ordinary.open_handed_over(folder.path());
        assert_eq!(waiting(), 0);
    }

    /// A page of settings that is open in one window does not write old values over what another
    /// window saved.
    #[test]
    fn an_open_page_of_settings_follows_the_other_window() {
        let folder = tempfile::tempdir().expect("a folder");
        let (mut a, mut b) = two_windows(folder.path());
        let _ = a.open_settings(OpenAt::Menu);
        set(&mut b, "startup.open", "last_tabs");
        let _ = a.update(Message::Gone(0));
        let _ = a.settings_changed();
        assert_eq!(in_force(&a, "startup.open"), "last_tabs");
        let page = a.settings.as_ref().expect("the page of settings");
        assert_eq!(page.profile, a.loaded.borrow().profile);
    }

    /// A page with no title is named by its address in the window's title (issue #2555).
    #[test]
    fn the_window_of_a_page_without_a_title_is_named_by_its_address() {
        let folder = tempfile::tempdir().expect("a folder");
        let (mut window, _) = two_windows(folder.path());
        let tab = window.tabs.active_mut();
        tab.content = crate::tab::Content::Web;
        tab.page.url = Some("https://example.org/a/supported_browsers".to_owned());
        assert_eq!(
            window.title(),
            crate::strings::window_title(Some("example.org/supported_browsers"))
        );
    }
}
