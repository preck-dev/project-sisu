// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! How the window starts: its fields, the page it opens with, and the tree of the start page.

use super::*;
use crate::data_folder;

/// The physical pixels of the engine's first page, for a window opened at `window` with the text
/// size `text_scale`: what the window's first layout will give it. A page that runs before that
/// layout reads the same size as after it (issue #1310). Iced makes the window `text_scale` times
/// as large, so the room for the page in logical pixels does not change with the text size. The
/// layout rounds each edge of the page to a whole physical pixel by itself, so the page's top and
/// bottom are rounded here before one is taken from the other. The system's own scale is not known
/// before the window is open: where it is not a whole number, the height can be one pixel off.
fn first_page_size((width, height): (u32, u32), text_scale: f32) -> PhysicalSize<u32> {
    let physical = |logical: u32| (logical as f32 * text_scale).round() as u32;
    PhysicalSize::new(
        physical(width).max(1),
        physical(height)
            .saturating_sub(physical(look::CHROME_HEIGHT))
            .max(1),
    )
}

impl App {
    pub(super) fn boot(options: Options) -> (App, Task<Message>) {
        App::boot_as(options, WindowKind::Ordinary)
    }

    /// [`App::boot`] with a window of this kind. A private window is offered to nobody yet
    /// (rule PV9 of `docs/design/ux/windows.md`): the tests make one.
    pub(super) fn boot_as(options: Options, kind: WindowKind) -> (App, Task<Message>) {
        let (sender, receiver) = mpsc::unbounded();
        let _ = WAKE_SENDER.set(sender);
        if let Ok(mut slot) = WAKE_RECEIVER.lock() {
            *slot = Some(receiver);
        }

        // The system's contrast theme is read now; whether it is set to light or dark is asked
        // of Iced below, and the answer arrives as a message.
        let system = look::System {
            dark: false,
            contrast: appearance::contrast(),
        };
        let (mut app, hook) = App::without_engine_as(options, system, kind);

        let start = app.choose_start_page();
        let size = first_page_size(app.options.size, app.text_scale);
        limit::step("starting the engine");
        // The engine starts with the proxy of the settings, so that nothing leaves before it is
        // told of them.
        let proxy = crate::settings::proxy::preferences(&app.context, &app.loaded.borrow().profile);
        let less_motion =
            settings_window::asks_less_motion(&app.loaded.borrow().profile, &app.context);
        let embedded = settings_window::embedded(&app.loaded.borrow().profile, &app.context);
        let storage = app
            .options
            .profile
            .as_ref()
            .map(|folder| folder.join(data_folder::WEBSITES));
        // "Delete cookies and site data on close": also here, before the first page, for what a
        // window that was killed has left.
        if let Some(folder) = &storage &&
            app.deletes_site_data_on_close()
        {
            forget_websites(folder);
        }
        // The blocker as private pages have it, with the choices of private windows (rule SW6).
        let private_hook = hook.clone().map(|hook| {
            let shared = app.site.shared();
            hook.with_exception(Arc::new(move |page| shared.is_off_for_private(page)))
        });
        match Engine::with_storage_of(
            kind,
            private_hook,
            wake,
            size,
            app.text_scale,
            start,
            hook,
            Some(&proxy),
            less_motion,
            storage,
            Some(&embedded),
        ) {
            Ok(engine) => {
                limit::step("opening the window");
                engine.set_system_less_motion(app.less_motion);
                engine.set_system_scroll_bars(
                    app.system.contrast,
                    appearance::always_show_scroll_bars(),
                );
                app.engine = Some(engine);
                app.apply_zoom();
                app.apply_source();
                app.apply_place();
                app.apply_popup_sites();
                app.restore_tabs();
                if app.options.takes_second_starts &&
                    let Some(folder) = app.options.profile.clone()
                {
                    watch_for_second_starts(folder);
                }
            },
            Err(error) => {
                note!("preck-shell: {error}");
                app.problem = Some(error.to_string());
                if app.script.is_some() {
                    EXIT_CODE.store(1, Ordering::Relaxed);
                    return (app, exit());
                }
            },
        }
        // The new tab page opens with the cursor in the address field (section 5.5). The welcome
        // page does not take the keyboard: the first Tab goes to its first choice.
        let focus = match app.tabs.active().content {
            Content::Start(StartPage::NewTab) => app.set_focus(Focus::Address),
            Content::Settings => app.set_focus(Focus::Page),
            Content::Bookmarks => app.set_focus(Focus::Page),
            Content::History => app.set_focus(Focus::Page),
            // The report page has the keyboard on its first stop (rule NK2).
            Content::Report => app.set_focus(Focus::Stop(0)),
            Content::Downloads => app.set_focus(Focus::Page),
            _ => Task::none(),
        };
        // The addresses that waited for the first-run screen open in front of what is there.
        let mut tasks = vec![focus, system::theme().map(Message::SystemMode)];
        if app.engine.is_some() {
            for address in std::mem::take(&mut app.options.then_open) {
                tasks.push(app.open_in_front(address));
            }
        }
        (app, Task::batch(tasks))
    }

    /// The window that "New window" or "New private window" opens from this one (rules WN1 and
    /// WN9): one tab on the new tab page with the cursor in the address field, at the size of
    /// this window, over the same profile and the same Servo.
    pub(super) fn another(&self, kind: WindowKind) -> (App, Task<Message>) {
        let opened = start_page::open(StartPage::NewTab);
        let url = opened
            .load
            .unwrap_or_else(|| Url::parse("about:blank").expect("a fixed address"));
        let mut app = self.window_beside(url, kind);
        let tab = app.tabs.active_mut();
        tab.content = Content::Start(StartPage::NewTab);
        tab.address = opened.address;
        let focus = app.set_focus(Focus::Address);
        (app, focus)
    }

    /// The private window that "Open link in private window" asks for: one tab, which loads
    /// `url`, with nothing of the page that the link was on.
    pub(super) fn another_at(&self, url: Url, kind: WindowKind) -> (App, Task<Message>) {
        let mut app = self.window_beside(url.clone(), kind);
        let tab = app.tabs.active_mut();
        tab.content = Content::Web;
        tab.address = url.to_string();
        let focus = app.set_focus(Focus::Page);
        (app, focus)
    }

    /// A further window of last time, which holds the tabs `saved` (rule WN8). With `unloaded`
    /// (after a restart that the window asked for, rule TB12) they stand beside a new tab and
    /// none is loaded; otherwise one of them is shown and all are loaded, as in the first window.
    pub(super) fn another_with(&self, saved: SavedTabs, unloaded: bool) -> (App, Task<Message>) {
        if unloaded {
            let (mut app, focus) = self.another(WindowKind::Ordinary);
            app.restore_unloaded(saved);
            app.keep_in_list();
            return (app, focus);
        }
        let shown = saved.shown_at_start();
        let Some(url) = saved
            .tabs
            .get(shown)
            .and_then(|(address, _)| parse_address(address).ok())
        else {
            return self.another(WindowKind::Ordinary);
        };
        let mut app = self.window_beside(url.clone(), WindowKind::Ordinary);
        let tab = app.tabs.active_mut();
        tab.content = Content::Web;
        tab.address = url.to_string();
        app.restore = Some((saved, shown));
        app.restore_tabs();
        (app, Task::none())
    }

    /// The window that a tab moves to from this one, with one new tab, which the caller closes
    /// once the moved one is there (rule WN5).
    pub(super) fn for_moved_tab(&self) -> App {
        self.window_beside(
            Url::parse("about:blank").expect("a fixed address"),
            self.kind,
        )
    }

    /// One more window of this window's size, over the same profile and the same Servo, whose
    /// first page loads `url`. The caller says what its one tab is.
    fn window_beside(&self, url: Url, kind: WindowKind) -> App {
        let mut options = self.options.for_another_window();
        options.size = (
            self.window_width.round().max(1.0) as u32,
            self.window_height.round().max(1.0) as u32,
        );
        let mut app = App::window_as(self.program.clone(), options, self.system, kind);
        app.less_motion = self.less_motion;
        app.keyboard_cues = self.keyboard_cues;
        app.kept_said = None;
        app.restyle();
        let size = first_page_size(app.options.size, app.text_scale);
        match self
            .engine
            .as_ref()
            .map(|engine| engine.another_window(size, app.text_scale, url, kind))
        {
            Some(Ok(engine)) => {
                app.engine = Some(engine);
                app.apply_zoom();
                app.apply_source();
                app.apply_place();
            },
            Some(Err(error)) => {
                note!("preck-shell: {error}");
                app.problem = Some(error.to_string());
            },
            // Only in the tests, which run without an engine.
            None => {},
        }
        app
    }

    /// The window as it is before its engine starts, and what the engine is to be given of the
    /// content blocker. The tests of the window's wiring start here.
    #[cfg(test)]
    pub(super) fn without_engine(options: Options, system: look::System) -> (App, Option<Hook>) {
        App::without_engine_as(options, system, WindowKind::Ordinary)
    }

    pub(super) fn without_engine_as(
        options: Options,
        system: look::System,
        kind: WindowKind,
    ) -> (App, Option<Hook>) {
        limit::step("reading the profile");
        let (program, hook) = Program::open(&options);
        (App::window_as(program, options, system, kind), hook)
    }

    /// One more window over what the program holds: its own tabs, focus, panels and pages.
    #[cfg(test)]
    pub(super) fn window(program: Program, options: Options, system: look::System) -> App {
        App::window_as(program, options, system, WindowKind::Ordinary)
    }

    /// One more window of this kind over what the program holds.
    pub(super) fn window_as(
        program: Program,
        mut options: Options,
        system: look::System,
        kind: WindowKind,
    ) -> App {
        // Every window is of the profile that the program holds.
        options.profile.clone_from(&program.folder);
        let number = program.open_window(kind);
        // A private window has no tabs for the files of the tabs (rules WN8 and PV2): no row,
        // and 0 is no row's id.
        let row = if kind.is_private() {
            0
        } else {
            program.open_tabs.borrow_mut().add()
        };
        let context = program.context.clone();
        let loaded = program.loaded.clone();
        let text_scale = settings_window::text_scale(&loaded.borrow().profile, &context);
        let bookmarks = BookmarkPage::over(
            program.bookmarks.clone(),
            program.bookmarks_unreadable.clone(),
        );
        let bookmarks_store = options.profile.as_deref().map(BookmarkStore::new);
        let mut history =
            HistoryPage::over(program.history.clone(), program.history_unreadable.clone());
        history.keeping = settings_window::keeps_history(&loaded.borrow().profile, &context);
        let history_store = options.profile.as_deref().map(HistoryStore::new);
        let settings_seen = loaded.borrow().changes;
        let applied = loaded.borrow().profile.clone();
        let mut app = App {
            kind,
            close_question: None,
            closing: false,
            number,
            focused: true,
            focus_heard: false,
            shown: false,
            takes_keyboard: false,
            wants_window: None,
            cleared_site: None,
            tab_move: None,
            other_windows: Vec::new(),
            applied,
            bookmarks,
            bookmarks_items: Vec::new(),
            bookmarks_store,
            history,
            history_items: Vec::new(),
            history_store,
            suggestions: None,
            suggestions_held: false,
            announced: Default::default(),
            typed_count: 0,
            engine: None,
            problem: None,
            tabs: Tabs::default(),
            tiles: start_page::default_sites(),
            backdrop: Default::default(),
            tiles_seen: None,
            tile_edit: Default::default(),
            tile_edit_tab: None,
            resizes: 0,
            resizing: false,
            customising: None,
            suggestions_below: false,
            sites: program.sites.clone(),
            choices: Choices::default(),
            demo_panel: false,
            frame: None,
            frames: 0,
            redraws: 0,
            scale: 1.0,
            window_width: options.size.0 as f32,
            window_height: options.size.1 as f32,
            page_size: None,
            access: Access::default(),
            site: program.site.another(),
            notice: notice::State::default(),
            notice_shown: None,
            report_text: text_editor::Content::new(),
            load: Load::default(),
            load_began_at: 0,
            loaded_at: None,
            less_motion: appearance::reduced_motion(),
            surfaces: Default::default(),
            blocker_failed: program.blocker_failed.clone(),
            panel_closed_by_page: false,
            focus: Focus::default(),
            by_keyboard: false,
            keyboard_cues: appearance::keyboard_cues(),
            system,
            // Set from the settings below (`restyle`).
            paint: Paint::new(look::Colours::new(
                look::Scheme::default(),
                look::Variant::Light,
                &system,
            )),
            script: None,
            smooth: options.check_smooth.then(|| Box::new(smooth::Run::new())),
            screenshot_path: None,
            bench: None,
            started: Instant::now(),
            stats: Stats::default(),
            stats_printed: false,
            _pages: None,
            settings: None,
            settings_items: Vec::new(),
            loaded,
            settings_seen,
            context,
            text_scale,
            licences: None,
            permissions: Permissions::over(&program.answers),
            held: Held::default(),
            notifications: Notifications::new(),
            new_document: false,
            question_from: Focus::Page,
            question_shown: None,
            page_keys: PageKeys::default(),
            // The engine starts with the keyboard on its page.
            page_told: true,
            middle: Default::default(),
            parked: HashMap::new(),
            tabs_pointer: None,
            label_pressed: None,
            tabs_said: None,
            chrome: (OWN_TITLE_BAR && !options.system_title_bar).then(Chrome::default),
            hand: Hand::default(),
            drag: Default::default(),
            tab_scroll: 0.0,
            restore: None,
            after_restart: None,
            row,
            more_windows: Vec::new(),
            remembered: SavedTabs::default(),
            find: find::FindState::default(),
            zoom: zoom::ZoomState::over(program.zoom.another(), options.profile.as_deref()),
            blocked_days: program.blocked_days.clone(),
            downloads: program.downloads.clone(),
            downloads_open: false,
            downloads_menu: None,
            downloads_search: String::new(),
            menu: menu::MenuState::default(),
            select: None,
            page_message: None,
            select_took: None,
            key_used: None,
            file_dialog: None,
            shift_held: false,
            wants_address: None,
            tab_menu: None,
            downloads_said: None,
            card_said: options.say_of_card,
            kept_said: options
                .keeps_nothing
                .as_ref()
                .and_then(data_folder::Nothing::said),
            options,
            program,
        };
        // Everything that keeps something apart for private windows is told which this is.
        app.permissions.set_window(kind);
        app.site.set_window(kind);
        app.zoom.set_window(kind);
        app.notice.set_window(kind);
        app.show_rings();
        app.apply_permission_settings();
        app.apply_proxy();
        app.apply_blocking();
        app.restyle();
        app
    }

    /// Decides which page to open, and sets up the script if there is one.
    pub(super) fn choose_start_page(&mut self) -> Url {
        // The page test of the tabs, or one of the runs after it (`check_tabs.rs`).
        let tabs_run = if self.options.check_tabs {
            Some(check_tabs::Run::First)
        } else if self.options.check_tabs_again {
            Some(check_tabs::Run::Again)
        } else if self.options.check_tabs_restarted {
            Some(check_tabs::Run::Restarted)
        } else {
            None
        };
        if let Some(run) = tabs_run &&
            let Err(error) = self.start_tabs_check(run)
        {
            self.problem = Some(error);
            note!(
                "preck-shell: {}",
                self.problem.as_deref().unwrap_or_default()
            );
            EXIT_CODE.store(1, Ordering::Relaxed);
        }
        // The page test of typing in the address field (`check_typing.rs`).
        if self.options.check_typing &&
            let Err(error) = self.start_typing_check()
        {
            self.problem = Some(error);
            note!(
                "preck-shell: {}",
                self.problem.as_deref().unwrap_or_default()
            );
            EXIT_CODE.store(1, Ordering::Relaxed);
        }
        // The page test of downloads (`check_downloads.rs`).
        if self.options.check_downloads &&
            let Err(error) = self.start_downloads_check()
        {
            self.problem = Some(error);
            note!(
                "preck-shell: {}",
                self.problem.as_deref().unwrap_or_default()
            );
            EXIT_CODE.store(1, Ordering::Relaxed);
        }
        // The page test of stopping a load (`check_stop.rs`).
        if self.options.check_stop &&
            let Err(error) = self.start_stop_check()
        {
            self.problem = Some(error);
            note!(
                "preck-shell: {}",
                self.problem.as_deref().unwrap_or_default()
            );
            EXIT_CODE.store(1, Ordering::Relaxed);
        }
        // The page test of the place in Settings (`check_place.rs`).
        if self.options.check_place &&
            let Err(error) = self.start_place_check()
        {
            self.problem = Some(error);
            note!(
                "preck-shell: {}",
                self.problem.as_deref().unwrap_or_default()
            );
            EXIT_CODE.store(1, Ordering::Relaxed);
        }
        if self.options.check {
            let wasm = compiles_wasm(
                BOA,
                option_env!("PRECK_RELEASE_TAG").is_some(),
                self.options.sandbox,
            );
            match write_test_pages(wasm) {
                Ok((directory, one, two)) => {
                    self.script = Some(Script::check(
                        one.to_string(),
                        two.to_string(),
                        self.options.screenshot.clone(),
                        wasm,
                    ));
                    self._pages = Some(directory);
                    let tab = self.tabs.active_mut();
                    tab.content = Content::Web;
                    tab.address = one.to_string();
                    return one;
                },
                Err(error) => {
                    self.problem = Some(format!("the test pages could not be written: {error}"));
                    note!(
                        "preck-shell: {}",
                        self.problem.as_deref().unwrap_or_default()
                    );
                    EXIT_CODE.store(1, Ordering::Relaxed);
                },
            }
        }

        // `--check-smooth` with no address scrolls a page of the program's own.
        if self.options.check_smooth && self.options.address.is_none() {
            match write_smooth_page() {
                Ok((directory, page)) => {
                    self._pages = Some(directory);
                    let tab = self.tabs.active_mut();
                    tab.content = Content::Web;
                    tab.address = page.to_string();
                    return page;
                },
                Err(error) => {
                    note!("preck-shell: the test page could not be written: {error}");
                    EXIT_CODE.store(1, Ordering::Relaxed);
                },
            }
        }

        // The engine always has a page, and its own blank one stands behind the window's pages.
        // The window's pages ask it for nothing (`start_page::open`).
        let blank = Url::parse("about:blank").expect("a fixed address");
        if self.options.address.as_deref().is_some_and(|typed| {
            typed
                .trim()
                .eq_ignore_ascii_case(strings::settings::ADDRESS)
        }) {
            self.show_settings(OpenAt::Menu);
            if let Some(path) = self.options.screenshot.clone() &&
                self.script.is_none()
            {
                self.script = Some(Script::screenshot_only(path));
            }
            return blank;
        }
        // The address of the page of downloads, given at the start: the page is shown, with the
        // new tab page behind it. Nothing is asked of the engine (rule DL7).
        if self.options.address.as_deref().is_some_and(|typed| {
            typed
                .trim()
                .eq_ignore_ascii_case(strings::downloads::ADDRESS)
        }) {
            let tab = self.tabs.active_mut();
            tab.return_to = Content::Start(StartPage::NewTab);
            tab.content = Content::Downloads;
            tab.address = strings::downloads::ADDRESS.to_string();
            if let Some(path) = self.options.screenshot.clone() &&
                self.script.is_none()
            {
                self.script = Some(Script::screenshot_only(path));
            }
            return blank;
        }
        if self.options.address.as_deref().is_some_and(|typed| {
            typed
                .trim()
                .eq_ignore_ascii_case(strings::bookmarks::ADDRESS)
        }) {
            self.show_bookmarks(BookmarkOpenAt::Top);
            if let Some(path) = self.options.screenshot.clone() {
                self.script = Some(Script::screenshot_only(path));
            }
            return blank;
        }
        if self
            .options
            .address
            .as_deref()
            .is_some_and(|typed| typed.trim().eq_ignore_ascii_case(strings::history::ADDRESS))
        {
            self.show_history();
            if let Some(path) = self.options.screenshot.clone() {
                self.script = Some(Script::screenshot_only(path));
            }
            return blank;
        }
        // The tabs of last time, when the person asked for them (the setting `startup.open`): one
        // of them is this window's first tab, and the others are opened round it (rules TB11 and
        // GR11). Not after a restart that the window asked for: then the tabs that were open are
        // opened beside the first tab, unloaded (`restore_tabs`).
        if self.options.address.is_none() &&
            !self.kind.is_private() &&
            !self.options.welcome &&
            !self.options.check_start_pages &&
            !self.loaded.borrow().restarts_with_tabs() &&
            settings_window::opens_last_tabs(&self.loaded.borrow().profile, &self.context) &&
            let Some(store) = &self.loaded.borrow().store
        {
            let mut windows = store.last_tabs();
            for tabs in &mut windows {
                tabs.retain(|address| parse_address(address).is_ok());
            }
            windows.retain(|tabs| !tabs.is_empty());
            // The first window is this one; the others are opened once this one is (rule WN8).
            let mut windows = windows.into_iter();
            let last = windows.next().unwrap_or_default();
            self.more_windows = windows.map(|tabs| (tabs, false)).collect();
            let shown = last.shown_at_start();
            if let Some((address, _)) = last.tabs.get(shown) {
                self.options.address = Some(address.clone());
                self.restore = Some((last, shown));
            }
        }
        let Some(typed) = self.options.address.clone() else {
            let page = if self.options.welcome || self.options.check_start_pages {
                StartPage::Welcome
            } else {
                StartPage::NewTab
            };
            let opened = start_page::open(page);
            let tab = self.tabs.active_mut();
            tab.content = Content::Start(page);
            tab.address = opened.address;
            if self.options.check_start_pages {
                self.script = Some(Script::start_pages(self.options.screenshot.clone()));
            } else if let Some(path) = self.options.screenshot.clone() &&
                self.script.is_none()
            {
                self.script = Some(Script::screenshot_only(path));
            }
            return opened.load.unwrap_or(blank);
        };
        // The address of the report page, given at the start: a report about the browser (rule
        // NR1), with the new tab page behind it. Nothing is asked of the engine.
        if typed.trim().eq_ignore_ascii_case(REPORT_ADDRESS) {
            let facts = self.report_facts(report_rules::Kind::Browser);
            let tab = self.tabs.active_mut();
            tab.return_to = Content::Start(StartPage::NewTab);
            tab.content = Content::Report;
            tab.report = Some(ReportPage::new(facts));
            tab.address = REPORT_ADDRESS.to_owned();
            self.refresh_report_text();
            if let Some(path) = self.options.screenshot.clone() &&
                self.script.is_none()
            {
                self.script = Some(Script::screenshot_only(path));
            }
            return blank;
        }
        match parse_address(&typed) {
            Ok(url) => {
                let tab = self.tabs.active_mut();
                tab.content = Content::Web;
                tab.address = url.to_string();
                if let Some(path) = self.options.screenshot.clone() &&
                    self.script.is_none()
                {
                    let script = Script::screenshot_only(path);
                    self.script = Some(if self.options.after_notification {
                        script.after_notification()
                    } else {
                        script
                    });
                }
                url
            },
            Err(error) => {
                note!("{}", refused_line(&error));
                if let AddressError::CannotOpen(_) = error {
                    // NM8: an address of a kind that the browser cannot open, given to a tab
                    // that had no page. The tab shows the new tab page, and the line says so.
                    let opened = start_page::open(StartPage::NewTab);
                    let tab = self.tabs.active_mut();
                    tab.content = Content::Start(StartPage::NewTab);
                    tab.address = opened.address;
                    self.notice.sent_to(typed);
                    if let Some(path) = self.options.screenshot.clone() &&
                        self.script.is_none()
                    {
                        self.script = Some(Script::screenshot_only(path));
                    }
                    return blank;
                }
                let tab = self.tabs.active_mut();
                tab.address = typed;
                tab.refuse_address(&error);
                blank
            },
        }
    }

    /// An assistive tool has asked for the window's tree: the engine is asked to build the tree
    /// of the page too, which it does not do until now, and the window's tree is made again with
    /// the node the page's hangs from. Nothing of the page is handed over before that node is.
    pub(super) fn start_page_tree(&mut self) {
        if self.access.page_tree.is_none() &&
            let Some(engine) = &self.engine
        {
            self.access.page_tree = engine.start_page_tree();
            match self.access.page_tree {
                Some(_) => note!("preck-shell: the engine is asked to build the page's tree"),
                None => note!("preck-shell: the engine would not build the page's tree"),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use iced::advanced::widget::Tree;
    use iced::advanced::{Layout, Shell, clipboard, layout};
    use iced::time::Instant;
    use iced::{Event, Font, Pixels, Rectangle, mouse, window};

    use super::*;
    use crate::page_view::PageEvent;

    /// The size the window's first layout gives the page, in logical pixels.
    fn laid_out(app: &App) -> Size {
        let size = Size::new(app.options.size.0 as f32, app.options.size.1 as f32);
        let mut view = app.view();
        let renderer = crate::drawing::processor_renderer(Font::DEFAULT, Pixels(16.0));
        let mut tree = Tree::new(&view);
        let limits = layout::Limits::new(Size::ZERO, size);
        let node = view.as_widget_mut().layout(&mut tree, &renderer, &limits);
        let mut said = Vec::new();
        view.as_widget_mut().update(
            &mut tree,
            &Event::Window(window::Event::RedrawRequested(Instant::now())),
            Layout::new(&node),
            mouse::Cursor::Unavailable,
            &renderer,
            &mut clipboard::Null,
            &mut Shell::new(&mut said),
            &Rectangle::with_size(size),
        );
        said.into_iter()
            .find_map(|message| match message {
                Message::Page(PageEvent::Resized(size)) => Some(size),
                _ => None,
            })
            .expect("the page says its size")
    }

    /// Issues #550 and #1310: in every palette and variant, with either title bar and at larger
    /// text sizes, the page gets the size the engine was started with.
    #[test]
    fn the_first_page_has_the_size_the_window_will_give_it() {
        let system = look::System {
            dark: false,
            contrast: None,
        };
        for system_title_bar in [false, true] {
            let options = Options {
                system_title_bar,
                ..Options::default()
            };
            let (mut app, _) = App::without_engine(options, system);
            app.tabs.active_mut().content = Content::Web;
            for text_scale in [1.0, 1.25, 1.5, 2.0] {
                app.text_scale = text_scale;
                let guess = first_page_size(app.options.size, text_scale);
                for scheme in [
                    look::Scheme::Fjord,
                    look::Scheme::Birch,
                    look::Scheme::Aurora,
                    look::Scheme::Kaamos,
                ] {
                    for variant in [
                        look::Variant::Light,
                        look::Variant::Dark,
                        look::Variant::HighContrast,
                    ] {
                        app.paint = Paint::new(look::Colours::new(scheme, variant, &system));
                        let size = laid_out(&app);
                        // In physical pixels, as `apply_size` gives it to the engine.
                        let physical = |logical: f32| (logical * app.pixel_scale()).round() as u32;
                        assert_eq!(
                            (physical(size.width), physical(size.height)),
                            (guess.width, guess.height),
                            "{scheme:?} {variant:?} {system_title_bar} {text_scale}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn the_first_page_grows_with_the_text_size() {
        let chrome = look::CHROME_HEIGHT;
        assert_eq!(
            first_page_size((1000, chrome + 400), 1.5),
            PhysicalSize::new(1500, 600)
        );
        assert_eq!(first_page_size((0, 0), 1.0), PhysicalSize::new(1, 1));
    }
}
