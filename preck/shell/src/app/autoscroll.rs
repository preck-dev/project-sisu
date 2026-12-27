// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Scrolling with the middle button (issue #1227; the model is `autoscroll.rs`), and the link
//! that was clicked with it.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use servo::LinkLoad;

use super::*;
use crate::autoscroll::{Axes, sign_picture};
use crate::page_view::Sign;

/// How long after a release of the middle button a link may still be opened for it.
const LINK_WAIT: Duration = Duration::from_secs(5);

/// How many releases are kept for links that have not been said yet.
const MOST_RELEASES: usize = 8;

/// What the window keeps of the scrolling with the middle button.
#[derive(Default)]
pub(super) struct MiddleScroll {
    model: crate::autoscroll::Autoscroll<mouse::Button, (TabId, u64), u64>,
    /// The picture of the sign, while scrolling.
    picture: Option<Handle>,
    /// The releases of the middle button that the shown page got and that have opened no
    /// link: the tab and document of each, and when it was.
    releases: VecDeque<((TabId, u64), Instant)>,
}

impl MiddleScroll {
    fn released_on(&mut self, place: (TabId, u64), now: Instant) {
        if self.releases.len() == MOST_RELEASES {
            self.releases.pop_front();
        }
        self.releases.push_back((place, now));
    }

    /// Which of `links` are opened while the window shows `place`: one for each release there.
    fn links_to_open(
        &mut self,
        place: Option<(TabId, u64)>,
        links: Vec<(Url, Url, LinkLoad)>,
        now: Instant,
    ) -> Vec<(Url, LinkLoad)> {
        self.releases
            .retain(|(_, at)| now.saturating_duration_since(*at) <= LINK_WAIT);
        links
            .into_iter()
            .filter(|(url, from, _)| opens_behind(url, from))
            .filter_map(|(url, _, link)| {
                let release = self
                    .releases
                    .iter()
                    .position(|(on, _)| Some(*on) == place)?;
                self.releases.remove(release);
                Some((url, link))
            })
            .collect()
    }
}

impl App {
    /// A button went down or up over the page. Says whether it was taken here: the click that
    /// ends the scrolling does nothing else.
    pub(super) fn autoscroll_takes(&mut self, button: mouse::Button, pressed: bool) -> bool {
        let taken = self.middle.model.takes(button, pressed);
        self.autoscroll_settle();
        taken
    }

    /// The page got a press or a release at `point`, as the engine's event `id`.
    pub(super) fn autoscroll_button(
        &mut self,
        button: mouse::Button,
        pressed: bool,
        point: Point,
        id: Option<u64>,
    ) {
        if pressed {
            self.middle.model.end();
            if button == mouse::Button::Middle &&
                settings_window::scrolls_with_middle_button(
                    &self.loaded.borrow().profile,
                    &self.context,
                )
            {
                let place = self.autoscroll_place();
                self.middle.model.press((point.x, point.y), place, id);
            }
        } else if button == mouse::Button::Middle {
            let now = Instant::now();
            self.middle.model.release(now);
            if let Some(place) = self.autoscroll_place() {
                self.middle.released_on(place, now);
            }
        }
        self.autoscroll_settle();
    }

    /// The pointer moved. Says whether the page is not to hear of it.
    pub(super) fn autoscroll_moved(&mut self, point: Point) -> bool {
        self.middle.model.moved((point.x, point.y));
        let scrolling = self.middle.model.is_scrolling();
        if scrolling {
            self.send_autoscroll_speed();
        }
        scrolling
    }

    /// The wheel turned over the page. Says whether that only ended the scrolling.
    pub(super) fn autoscroll_takes_wheel(&mut self) -> bool {
        let taken = self.middle.model.wheel();
        self.autoscroll_settle();
        taken
    }

    /// Ends the scrolling, and forgets a press that waits for the engine.
    pub(super) fn end_autoscroll(&mut self) {
        self.middle.model.end();
        self.autoscroll_settle();
    }

    /// Takes what the engine said of middle clicks: a press that the page left to the window,
    /// and links to open behind.
    pub(super) fn pump_middle(&mut self) -> Task<Message> {
        let Some(engine) = &self.engine else {
            return Task::none();
        };
        let press = engine.take_middle_press();
        let links = engine.take_middle_links();
        if let Some(press) = press {
            let scale = self.pixel_scale();
            self.middle_answered(press, Instant::now(), |app, x, y| {
                app.engine
                    .as_ref()?
                    .start_autoscroll(x * scale, y * scale)
                    .map(|(sideways, up_and_down)| Axes {
                        sideways,
                        up_and_down,
                    })
            });
        }
        let place = self.autoscroll_place();
        let opened = self.middle.links_to_open(place, links, Instant::now());
        Task::batch(
            opened
                .into_iter()
                .map(|(url, link)| self.open_link_tab(url, link))
                .collect::<Vec<_>>(),
        )
    }

    /// The page left the press `press` to the window. If the window still waits for that one,
    /// `axes` takes hold of the area there, and the scrolling begins.
    fn middle_answered(
        &mut self,
        press: u64,
        now: Instant,
        axes: impl FnOnce(&Self, f32, f32) -> Option<Axes>,
    ) {
        let Some((x, y)) = self.middle.model.answered(press, now) else {
            return;
        };
        let axes = axes(self, x, y);
        self.middle.model.start(axes);
        if let Some((_, axes)) = self.middle.model.sign() {
            let scale = self.pixel_scale();
            let (side, pixels) = sign_picture(scale, axes);
            self.middle.picture = Some(Handle::from_rgba(side, side, pixels));
            self.send_autoscroll_speed();
        }
    }

    /// The scrolling ends when the tab or its page is no longer the one it began on.
    pub(super) fn autoscroll_follow(&mut self) {
        if !self.middle.model.is_idle() {
            let place = self.autoscroll_place();
            self.middle.model.now_at(place);
            self.autoscroll_settle();
        }
    }

    /// Escape ends the scrolling, and is then nobody else's: the window and the page each hear
    /// of a key in a message of their own, and of its release. Says whether this message is one
    /// of those.
    pub(super) fn autoscroll_takes_key(&mut self, message: &Message) -> bool {
        use keyboard::key::Named;
        let released = match message {
            Message::Key(shortcut) if shortcut.key == Key::Escape => false,
            Message::Chord(chord) if chord == "Escape" => false,
            Message::PageKey(keyboard::Event::KeyPressed { key, .. })
                if *key == keyboard::Key::Named(Named::Escape) =>
            {
                false
            },
            Message::PageKey(keyboard::Event::KeyReleased { key, .. })
                if *key == keyboard::Key::Named(Named::Escape) =>
            {
                true
            },
            _ => return false,
        };
        let taken = self.middle.model.escape(released);
        self.autoscroll_settle();
        taken
    }

    /// The sign over the page, while scrolling.
    pub(super) fn autoscroll_sign(&self) -> Option<Sign> {
        let ((x, y), axes) = self.middle.model.sign()?;
        Some(Sign {
            at: Point::new(x, y),
            picture: self.middle.picture.clone()?,
            sideways: axes.sideways,
            up_and_down: axes.up_and_down,
        })
    }

    /// Stops the page and takes the sign away, if the scrolling is over.
    fn autoscroll_settle(&mut self) {
        if !self.middle.model.is_scrolling() &&
            self.middle.picture.take().is_some() &&
            let Some(engine) = &self.engine
        {
            engine.stop_autoscroll();
        }
    }

    fn autoscroll_place(&self) -> Option<(TabId, u64)> {
        let tab = self.tabs.active();
        let engine = self.engine.as_ref()?;
        (tab.content == Content::Web && self.ours().is_none()).then(|| (tab.id, engine.document()))
    }

    fn send_autoscroll_speed(&self) {
        if let Some(engine) = &self.engine {
            let (x, y) = self.middle.model.speed();
            let scale = self.pixel_scale();
            engine.set_autoscroll_speed(x * scale, y * scale);
        }
    }
}

/// Whether a link clicked with the middle button is opened: a page of the web, and a file only
/// of the same host from a document that is a file itself (`from`: the frame that holds the
/// link, not the tab).
fn opens_behind(url: &Url, from: &Url) -> bool {
    match url.scheme() {
        "http" | "https" => true,
        "file" => from.scheme() == "file" && url.host_str() == from.host_str(),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_middle_clicked_link_opens_for_the_web_and_a_file_only_from_a_file() {
        let url = |address: &str| Url::parse(address).expect("an address");
        let web = url("https://example.org/");
        let file = url("file:///tmp/a.html");
        assert!(opens_behind(&url("http://example.org/a"), &web));
        assert!(opens_behind(&web, &file));
        assert!(opens_behind(&file, &file));
        assert!(!opens_behind(&file, &web));
        assert!(!opens_behind(&url("file://other-host/x"), &file));
        assert!(!opens_behind(&url("javascript:alert(1)"), &web));
        assert!(!opens_behind(&url("data:text/html,a"), &web));
    }

    /// A window with no engine.
    fn window() -> App {
        let system = look::System {
            dark: false,
            contrast: appearance::contrast(),
        };
        App::without_engine(Options::default(), system).0
    }

    /// Scrolling that began with a click at `place`. With no engine the window shows no
    /// page, which is the place `None`.
    fn scroll_at(app: &mut App, place: Option<(TabId, u64)>) {
        app.middle.model = Default::default();
        app.middle.model.press((100.0, 100.0), place, Some(1));
        app.middle.model.release(Instant::now());
        app.middle.model.start(Some(Axes {
            sideways: true,
            up_and_down: true,
        }));
        assert!(app.middle.model.is_scrolling());
    }

    #[test]
    fn the_window_ends_scrolling_for_each_thing_that_ends_it() {
        let point = Point::new(10.0, 10.0);
        let button = Message::Page(PageEvent::Button {
            button: mouse::Button::Left,
            pressed: true,
            point,
        });
        let ends = [
            Message::WindowUnfocused,
            Message::Page(PageEvent::PressedOutside),
            Message::Page(PageEvent::Wheel {
                delta: mouse::ScrollDelta::Lines { x: 0.0, y: 1.0 },
                point,
            }),
            button.clone(),
            Message::Chord("Escape".into()),
        ];
        let mut app = window();
        for message in ends {
            scroll_at(&mut app, None);
            let name = format!("{message:?}");
            let _ = app.update(message);
            assert!(app.middle.model.is_idle(), "{name}");
        }

        // The click that ended it is nobody's: its release is taken too.
        scroll_at(&mut app, None);
        let _ = app.update(button);
        assert!(app.middle.model.takes(mouse::Button::Left, false));
    }

    #[test]
    fn the_window_ends_scrolling_when_it_shows_another_place() {
        let mut app = window();
        // A message that ends nothing by itself.
        scroll_at(&mut app, None);
        let _ = app.update(Message::Page(PageEvent::Left));
        assert!(app.middle.model.is_scrolling());

        let place = Some((app.tabs.active().id, 0));
        scroll_at(&mut app, place);
        let _ = app.update(Message::Page(PageEvent::Left));
        assert!(app.middle.model.is_idle());
    }

    #[test]
    fn the_window_starts_only_for_the_press_that_it_waits_for_and_soon() {
        let both = |_: &App, _: f32, _: f32| {
            Some(Axes {
                sideways: true,
                up_and_down: true,
            })
        };
        let released = Instant::now();
        let mut app = window();
        app.middle.model.press((100.0, 100.0), None, Some(2));
        app.middle_answered(1, released, both);
        assert!(!app.middle.model.is_scrolling());
        app.middle_answered(2, released, both);
        assert!(app.middle.model.is_scrolling());

        app.middle.model = Default::default();
        app.middle.model.press((100.0, 100.0), None, Some(2));
        app.middle.model.release(released);
        app.middle_answered(2, released + Duration::from_secs(1), both);
        assert!(app.middle.model.is_idle());
    }

    #[test]
    fn a_release_of_the_button_opens_at_most_one_link() {
        let app = window();
        let tab = app.tabs.active().id;
        let (here, other) = ((tab, 1), (tab, 2));
        let link = |address: &str| {
            (
                Url::parse(address).expect("an address"),
                Url::parse("https://example.org/").expect("an address"),
                LinkLoad::default(),
            )
        };
        let two = || vec![link("https://example.org/a"), link("https://example.org/b")];
        let now = Instant::now();
        let mut middle = MiddleScroll::default();

        // With no release the window saw, nothing opens.
        assert!(middle.links_to_open(Some(here), two(), now).is_empty());

        middle.released_on(here, now);
        let opened = middle.links_to_open(Some(here), two(), now);
        assert_eq!(opened.len(), 1);
        assert_eq!(opened[0].0, link("https://example.org/a").0);
        assert!(middle.links_to_open(Some(here), two(), now).is_empty());

        // Two clicks that a busy page says afterwards open two.
        middle.released_on(here, now);
        middle.released_on(here, now);
        assert_eq!(middle.links_to_open(Some(here), two(), now).len(), 2);

        // Not while another tab or document is shown, nor long afterwards.
        middle.released_on(here, now);
        assert!(middle.links_to_open(Some(other), two(), now).is_empty());
        assert!(middle.links_to_open(None, two(), now).is_empty());
        let late = now + LINK_WAIT + Duration::from_millis(1);
        assert!(middle.links_to_open(Some(here), two(), late).is_empty());
    }
}
