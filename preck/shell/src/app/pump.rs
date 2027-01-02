// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the window does for the engine: the pump that takes its news and sends it on, the
//! page's own events, the size of the page area, and the steps of the self-check.

use super::*;

impl App {
    /// Lets the engine work, takes the new picture if there is one, and looks at the script.
    pub(super) fn pump(&mut self) -> Task<Message> {
        let Some(engine) = &self.engine else {
            return Task::none();
        };
        engine.spin();
        if engine.take_pages_on_processor() {
            self.card_said = Some(strings::PAGES_BY_PROCESSOR);
        }
        // What the blocker stopped, and the documents that began, for the site button's count.
        for seen in engine.take_seen() {
            // A new document ends what the engine said of the last one, for the line (NM5): on a
            // page of the web. The engine's blank page, which starts a document under the new
            // tab page, is not what an address given at the start was sent from.
            if matches!(seen, Seen::NewDocument(_)) {
                let on_start_page = self.tabs.active().content != Content::Web;
                self.notice.document_started(on_start_page);
                // What was asked of the old document is gone with it (rules PQ9 and PG6).
                self.new_document = true;
            }
            // A private window adds nothing to the count (rule PV2).
            if !self.kind.is_private() {
                self.blocked_days
                    .borrow_mut()
                    .see(&seen, blocked_days::today());
            }
            self.site.see(seen);
        }
        self.blocked_days.borrow_mut().save_soon();
        // The addresses that a page sent the tab to and that the browser cannot open (NM8): the
        // tab stayed where it was, and the line says so.
        for address in engine.take_refused() {
            self.notice.sent_to(address);
        }
        if self
            .blocker_failed
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::SeqCst))
        {
            self.site.set_blocker(SwitchBlocker::Unavailable);
        }
        // What the engine has to say of the page's tree is handed over first, so that the
        // window's own tree, if it changes with it, follows.
        self.forward_page_updates();
        let facts = if self.script.is_some() && self.access.page_tree.is_some() {
            self.access.reader.as_ref().map(Reader::facts)
        } else {
            None
        };
        let Some(engine) = &self.engine else {
            return Task::none();
        };
        // What pages asked for, which the window answers (`permission/`), and the notifications
        // that pages were allowed to show (`notification.rs`).
        let asks = engine.take_permission_asks();
        let incoming = engine.take_notifications();
        if let Some(frame) = engine.take_frame() {
            let started = Instant::now();
            let (width, height, timing) = (frame.width, frame.height, frame.timing);
            let after_the_clock = frame.after_the_clock;
            // With no pixels the window draws the shared texture.
            self.frame = frame
                .rgba
                .map(|rgba| Handle::from_rgba(width, height, rgba));
            self.frames += 1;
            let image = started.elapsed();
            self.stats.record(timing, image, width, height);
            if self.options.stats {
                let rate = self.engine.as_ref().and_then(Engine::screen_rate);
                self.stats.record_second(
                    started,
                    timing.paint,
                    timing.read_back + image,
                    rate,
                    (width, height),
                );
                // What became of the pictures handed to the screen.
                self.stats.take_handed();
                // Asking for the screen's card walks the adapters: not at every picture.
                if self.frames < 10 || self.frames.is_multiple_of(200) {
                    self.stats.drawn_by(engine.drawn_by(self.stats.window()));
                }
            }
            if let Some(run) = self.smooth.as_deref_mut() {
                run.page(
                    (width, height),
                    timing.paint,
                    timing.read_back + image,
                    after_the_clock,
                );
            }
        }

        let page = engine.page();
        if let Some(script) = self.script.as_mut() {
            script.observe(Observed {
                requested: &engine.requested(),
                shown: match self.tabs.active().content {
                    Content::Start(own) => Some(own),
                    Content::Web |
                    Content::Settings |
                    Content::Bookmarks |
                    Content::History |
                    Content::Report |
                    Content::Downloads => None,
                },
                tree_updates: engine.tree_updates_sent(),
                tree_asked: self.access.page_tree.is_some(),
                tree: facts.as_ref(),
            });
        }
        // The site that an open panel is about, and whether the tab still waits for its first
        // page: a panel that was opened before that one stays when it arrives.
        let site_before = self.reported_site();
        let tab = self.tabs.active_mut();
        let first_page_awaited = tab.content == Content::Web &&
            tab.page
                .url
                .as_deref()
                .is_none_or(|url| url == "about:blank");
        let loads_before = tab.page.loads;
        tab.adopt(page);
        // A page that finished loading is a visit (rule HI1).
        let visited: Vec<_> = tab.take_visited().into_iter().collect();
        self.note_visits(visited);
        // What the tabs that are behind were told, and what they asked.
        self.pump_behind();
        self.note_icons();
        self.location_follow();
        self.pump_downloads();
        self.permissions_step(asks);
        for notification in incoming {
            self.notifications.add(notification);
        }
        // A page of another site replaces the one the panel was about: the panel closes and says
        // so (rule SP3).
        if self.site.is_open() && !first_page_awaited && site_before != self.reported_site() {
            self.site.close_panel();
            self.panel_closed_by_page = true;
        }
        if self.script.is_some() && self.started.elapsed() > CHECK_TIMEOUT {
            let waiting_for = self.script.as_ref().map_or("nothing", Script::waiting_for);
            let seen = self
                .script
                .as_ref()
                .and_then(Script::tabs_seen)
                .or_else(|| self.script.as_ref().and_then(Script::downloads_seen))
                .or_else(|| self.script.as_ref().and_then(Script::place_seen))
                .or_else(|| self.script.as_ref().and_then(Script::stop_seen))
                .or_else(|| self.script.as_ref().and_then(Script::typing_seen))
                .map(|seen| format!(" ({seen})"))
                .unwrap_or_default();
            return self.perform(Action::Finish(Err(format!(
                "timed out after {} s, waiting for {waiting_for}{seen}",
                CHECK_TIMEOUT.as_secs()
            ))));
        }
        // The page left a press of Escape alone while it loaded.
        if self.engine.as_ref().is_some_and(Engine::take_unused_escape) && self.can_stop() {
            let _ = self.stop_load();
        }
        // The load, for the moving line and the two things said of it (NG1 to NG3).
        let loading = self.engine.as_ref().is_some_and(Engine::is_loading);
        let pending = self.engine.as_ref().and_then(Engine::pending_url).is_some();
        let tab = self.tabs.active();
        let shows_a_page = loading::shows_a_page(
            tab.content == Content::Web,
            pending,
            tab.page.url.as_deref(),
            // A page for a failure that stays while the next page loads does not hide the load.
            self.ours().is_some() && !(loading && tab.page.failure.is_some()),
        );
        let loads = tab.page.loads;
        let before = self.load;
        self.load = before.next(loading, shows_a_page, loads > self.load_began_at);
        if before != Load::Loading && self.load == Load::Loading {
            self.load_began_at = loads;
        }
        if before == Load::Loading && self.load == Load::Loaded {
            self.loaded_at = Some(Instant::now());
        }
        // A page that is arriving, or has arrived, has no ring round it.
        if (before != Load::Loading && self.load == Load::Loading) ||
            self.tabs.active().page.loads > loads_before
        {
            self.note(Cause::Loaded(self.focus));
        }
        let moved = self.focus_new_notice();
        let focus = self.access_state().focus;
        let report = self.report_screen();
        let tab_facts = self.tab_facts();
        let panel = self.status_text();
        let download_facts = self.script.is_some().then(|| self.downloads_facts());
        let place_facts = self.options.check_place.then(|| self.place_facts());
        let typing_facts = self.options.check_typing.then(|| self.typing_facts());
        let stop_facts = self.options.check_stop.then(|| self.stop_facts());
        let Some(script) = self.script.as_mut() else {
            return moved;
        };
        if let Some(facts) = download_facts {
            script.see_downloads(facts);
        }
        if let Some(facts) = place_facts {
            script.see_place(facts);
        }
        if let Some(facts) = typing_facts {
            script.see_typing(facts, &tab_facts, self.tabs.active_index());
        }
        if let Some(facts) = stop_facts {
            script.see_stop(facts);
        }
        script.see_report(report);
        script.see_panel(panel);
        script.see_tabs(
            tab_facts,
            self.tabs.active_index(),
            self.remembered.addresses(),
        );
        script.see_notification(self.notifications.shown().is_some());
        script.see_rings(self.paint.rings());
        script.see_field(&self.tabs.active().address, self.access.caret);
        let action = script.poll(&self.tabs.active().page, self.frames, self.redraws, focus);
        // Said before the action is done, which may be what hangs.
        if let Some(step) = script.step() {
            limit::step(&step);
        }
        match action {
            Some(action) => Task::batch([moved, self.perform(action)]),
            None => moved,
        }
    }

    /// Does what the script asks.
    pub(super) fn perform(&mut self, action: Action) -> Task<Message> {
        match action {
            Action::TypeAddress(typed) => {
                self.tabs.active_mut().address = typed;
                self.run(Command::GoToAddress)
            },
            Action::Back => self.run(Command::Back),
            Action::Forward => self.run(Command::Forward),
            Action::Reload => self.run(Command::Reload),
            // As a click arrives.
            Action::PressButton(command) => self.handle(Message::Pressed(command)),
            // As a person's key arrives: the window reads it, and the page is given it.
            Action::PageEscape => {
                let window = self.handle(Message::Key(Shortcut {
                    ctrl: false,
                    alt: false,
                    shift: false,
                    key: Key::Escape,
                }));
                let page = self.handle(Message::PageKey(escape_press()));
                Task::batch([window, page])
            },
            Action::TypeInField(typed) => self.type_address(typed),
            Action::PressEnter => self.run(Command::GoToAddress),
            // The thread that sleeps wakes the window, which then looks at the script again.
            Action::Pause => {
                Task::perform(address::after(Duration::from_secs(5)), |()| Message::Wake)
            },
            Action::FocusAddress => {
                self.demo_panel = true;
                self.run(Command::FocusAddress)
            },
            // As a person's key arrives, so that the ring follows it.
            Action::Key(shortcut) => self.handle(Message::Key(shortcut)),
            Action::Pointer => self.handle(Message::PointerDown),
            Action::OpenSettingsAtPlace => self.open_settings(OpenAt::Place),
            Action::TypeText(typed) => self.settings_text(&typed),
            Action::SettingsDown => self.handle(Message::SettingsInput(SettingsInput::Key(
                SettingsKey::Down,
            ))),
            // A text for the report's description, put in as an assistive tool does it: the
            // request names the node of the stop that holds the field (`SetValue`).
            Action::ReportDescribe(value) => match self.report_stop_index(ReportStop::Describe) {
                Some(index) => self.access_action(ActionRequest {
                    action: AccessAction::SetValue,
                    target_tree: TreeId::ROOT,
                    target_node: access::ours_button_node(index),
                    data: Some(ActionData::Value(value.into_boxed_str())),
                }),
                None => self.perform(Action::Finish(Err(
                    "the report page has no field for a description".to_string(),
                ))),
            },
            Action::AccessSetValue(value) => self.access_action(ActionRequest {
                action: AccessAction::SetValue,
                target_tree: TreeId::ROOT,
                target_node: access::ADDRESS,
                data: Some(ActionData::Value(value.into_boxed_str())),
            }),
            Action::AccessSelect(caret) => {
                // The request is made as the adapter makes it: two places in the field's text.
                let length = field::length(&self.tabs.active().address);
                self.access_action(ActionRequest {
                    action: AccessAction::SetTextSelection,
                    target_tree: TreeId::ROOT,
                    target_node: access::ADDRESS,
                    data: Some(ActionData::SetTextSelection(TextSelection {
                        anchor: access::text_position(caret.anchor, length),
                        focus: access::text_position(caret.focus, length),
                    })),
                })
            },
            Action::AssistiveToolAsks => {
                // What the adapter does when an assistive tool first asks: it tells the window.
                self.handle(Message::Platform(FromPlatform::Activated))
            },
            Action::AccessFocusLink(name) => self.ask_of_link(&name, AccessAction::Focus),
            Action::AccessPressLink(name) => self.ask_of_link(&name, AccessAction::Click),
            Action::EndDrawing => {
                if let Some(engine) = &self.engine {
                    engine.break_drawing_for_testing();
                }
                // Nothing of the engine draws after this, so the window is woken to look again.
                Task::batch([1, 3, 10].map(|seconds| {
                    Task::perform(address::after(Duration::from_secs(seconds)), |()| {
                        Message::Wake
                    })
                }))
            },
            Action::Screenshot(path) => {
                self.screenshot_path = Some(path);
                self.screenshot_task()
            },
            Action::Finish(result) => {
                // The tree the window describes itself with must have a node for each of its
                // controls, whatever system the check runs on.
                let tree = access::build(&self.access_state(), &Layout::default());
                let missing = access::missing_controls(&tree);
                let result = result.and_then(|()| {
                    if missing.is_empty() {
                        Ok(())
                    } else {
                        Err(format!(
                            "the accessibility tree has no node for: {}",
                            missing.join(", ")
                        ))
                    }
                });
                if let Some(script) = &self.script {
                    for line in script.report() {
                        println!("ok: {line}");
                    }
                    if missing.is_empty() {
                        println!(
                            "ok: the accessibility tree has a node for each of the {} controls",
                            strings::CONTROLS.len()
                        );
                    }
                }
                let passed = result.is_ok();
                match result {
                    Ok(()) => println!("preck-shell: the check passed"),
                    Err(reason) => {
                        note!("preck-shell: the check failed: {reason}");
                        EXIT_CODE.store(1, Ordering::Relaxed);
                    },
                }
                if passed && self.options.stats && self.frames > 0 {
                    // Time some redraws of the whole window first; the report comes after.
                    limit::step("timing redraws of the window");
                    return self.bench_round(Bench::default(), None);
                }
                self.print_stats();
                limit::step("closing the window and the engine");
                exit()
            },
        }
    }

    /// One step of the timing of redraws: records the one that just ended (if any) and asks for
    /// the next, or ends the program once there are enough.
    pub(super) fn bench_round(
        &mut self,
        mut bench: Bench,
        ended: Option<&Screenshot>,
    ) -> Task<Message> {
        if ended.is_some() &&
            let Some(started) = bench.started.take()
        {
            self.stats.record_redraw(started.elapsed());
            bench.rounds += 1;
        }
        if bench.rounds >= BENCH_ROUNDS {
            self.print_stats();
            limit::step("closing the window and the engine");
            return exit();
        }
        bench.started = Some(Instant::now());
        self.bench = Some(bench);
        self.screenshot_task()
    }

    pub(super) fn page_event(&mut self, event: PageEvent) -> Task<Message> {
        let scale = self.pixel_scale();
        match event {
            PageEvent::Resized(size) => {
                let first = self.page_size.is_none();
                self.page_size = Some(size);
                self.apply_size();
                if first {
                    // The window is open now, so it can be asked for its scale.
                    return self.window_task(|id| window::scale_factor(id).map(Message::Scale));
                }
            },
            PageEvent::Moved(point) => {
                if !self.autoscroll_moved(point) &&
                    let Some(engine) = &self.engine
                {
                    engine.mouse_moved(point.x * scale, point.y * scale);
                }
            },
            PageEvent::Left => {
                if let Some(engine) = &self.engine {
                    engine.mouse_left();
                }
            },
            PageEvent::PressedOutside => self.end_autoscroll(),
            PageEvent::Button {
                button,
                pressed,
                point,
            } => {
                // The click that ends scrolling with the middle button does nothing else.
                if self.autoscroll_takes(button, pressed) {
                    return Task::none();
                }
                let mut moved = Task::none();
                if pressed {
                    // A click on the page takes the keyboard to the page, out of the address
                    // field if it was there. A person who clicks the page that a typed address
                    // is about to replace means that page.
                    if let Some(engine) = &self.engine {
                        engine.end_wait();
                    }
                    moved = self.set_focus(Focus::Page);
                    // And it is a click for the next request of a page (rule PG1); it closes the
                    // question that is open unless that has only just appeared (rule PK9).
                    moved = Task::batch([moved, self.page_clicked()]);
                }
                let page_button = match button {
                    mouse::Button::Left => Some(PageButton::Left),
                    mouse::Button::Middle => Some(PageButton::Middle),
                    mouse::Button::Right => Some(PageButton::Right),
                    mouse::Button::Back => Some(PageButton::Back),
                    mouse::Button::Forward => Some(PageButton::Forward),
                    mouse::Button::Other(_) => None,
                };
                // With Shift the person's menu comes on any page, also where the keyboard
                // was not on the page when Shift went down.
                let shift = (pressed && button == mouse::Button::Right && self.shift_held)
                    .then(|| self.page_keys.shift_round_a_press())
                    .flatten();
                let id = match (&self.engine, page_button) {
                    (Some(engine), Some(page_button)) => {
                        let [down, up] = shift.map_or([None, None], |keys| keys.map(Some));
                        if let Some(down) = down {
                            engine.key(down);
                        }
                        engine.shift_held(self.shift_held);
                        let id = engine.mouse_button(
                            pressed,
                            page_button,
                            point.x * scale,
                            point.y * scale,
                        );
                        if let Some(up) = up {
                            engine.key(up);
                        }
                        Some(id)
                    },
                    _ => None,
                };
                if pressed &&
                    matches!(button, mouse::Button::Left | mouse::Button::Right) &&
                    let Some(input) = id &&
                    let Some(engine) = &self.engine
                {
                    engine.give_leave(input, self.zoom.ctrl);
                }
                self.autoscroll_button(button, pressed, point, id);
                return moved;
            },
            PageEvent::Wheel { delta, point } => {
                // The wheel ends scrolling with the middle button, and does no more.
                if self.autoscroll_takes_wheel() {
                    return Task::none();
                }
                // With Ctrl held down the wheel zooms the page and does not scroll it (rule PZ1).
                if self.zoom.ctrl {
                    return self.zoom_wheel(delta);
                }
                let wheel = match delta {
                    mouse::ScrollDelta::Lines { x, y } => PageWheel::Lines { x, y },
                    mouse::ScrollDelta::Pixels { x, y } => PageWheel::Pixels { x, y },
                };
                if let Some(engine) = &self.engine {
                    engine.wheel(wheel, point.x * scale, point.y * scale);
                }
            },
        }
        Task::none()
    }

    /// Gives the page as many physical pixels as the page area has.
    pub(super) fn apply_size(&self) {
        let (Some(engine), Some(size)) = (&self.engine, self.page_size) else {
            return;
        };
        let scale = self.pixel_scale();
        // A minimised window has no size: the page keeps the one it had.
        if size.width < 1.0 || size.height < 1.0 {
            return;
        }
        let width = (size.width * scale).round().max(1.0) as u32;
        let height = (size.height * scale).round().max(1.0) as u32;
        engine.resize(PhysicalSize::new(width, height), scale);
    }

    /// Physical pixels to one logical pixel of the page area: the window's scale, and the
    /// setting `appearance.text_size`, which makes the browser's own windows larger.
    pub(super) fn pixel_scale(&self) -> f32 {
        self.scale * self.text_scale
    }

    pub(super) fn print_stats(&mut self) {
        if self.options.stats && !self.stats_printed {
            self.stats_printed = true;
            self.stats.take_handed();
            print!("{}", self.stats.report());
        }
    }
}

/// A press of Escape, as Iced reports one, for the page test of stopping a load.
fn escape_press() -> iced::keyboard::Event {
    use iced::keyboard::{Event, Key, Location, Modifiers, key};

    Event::KeyPressed {
        key: Key::Named(key::Named::Escape),
        modified_key: Key::Named(key::Named::Escape),
        physical_key: key::Physical::Code(key::Code::Escape),
        location: Location::Standard,
        modifiers: Modifiers::empty(),
        text: None,
        repeat: false,
    }
}
