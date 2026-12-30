// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Draws the downloads button, its panel and the page `about:downloads` (rules DL5 to DL8 of
//! `docs/design/ux/downloads.md`).
//!
//! What is drawn is made from the same data that the accessibility tree is made from
//! ([`crate::download_page`]). The face of the button is words, not a picture: "Downloads", with
//! the share that has arrived beside it while a file comes, and a "!" while the last one did not
//! finish, so that nothing is told by a colour alone; a line under the words fills as the files
//! arrive. The head, the cards and the rows' buttons of the page are those of every list
//! (`list_view.rs`). Iced's buttons cannot hold the keyboard, so a ring is drawn round the
//! control that has it, as for every other control of the window.

use iced::advanced::widget::Id;
use iced::widget::{Space, Stack, button, column, container, row, scrollable, text};
use iced::{Element, Fill, Length, Padding};

use crate::download::Action;
use crate::download_page::{Bar, RowView, Screen, Stop};
use crate::icons::{Icon, Picture};
pub use crate::list_view::Around;
use crate::paint::Paint;
use crate::popup::Popup;
use crate::strings::downloads as words;
use crate::{fonts, list_view, look, sidebar_view, tap};

/// The ids that the survey finds the places of the button, the panel and the page by.
pub const BUTTON_ID: &str = "downloads-button";
pub const PANEL_ID: &str = "downloads-panel";
pub const PAGE_ID: &str = "downloads-page";
/// The id of the part of the panel that scrolls, which is all of it.
pub const PANEL_SCROLL_ID: &str = "downloads-panel-scroll";

/// How wide the panel is, in logical pixels.
const PANEL_WIDTH: f32 = look::DOWNLOADS_PANEL_WIDTH;
/// How tall the line of progress is.
const LINE_HEIGHT: f32 = look::DOWNLOADS_LINE_HEIGHT;

/// The id of the stop with this number of the panel.
pub fn panel_stop_id(index: usize) -> Id {
    Id::from(format!("downloads-panel-stop-{index}"))
}

/// The id of the row with this number of the panel.
pub fn panel_row_id(index: usize) -> Id {
    Id::from(format!("downloads-panel-row-{index}"))
}

/// The id of the part of the page `about:downloads` that scrolls.
pub const MAIN_ID: &str = "downloads-main";

/// The id of the stop with this number of the page.
pub fn page_stop_id(index: usize) -> Id {
    Id::from(format!("downloads-page-stop-{index}"))
}

fn ring<'a, M: 'a>(
    paint: Paint,
    control: impl Into<Element<'a, M>>,
    focused: bool,
) -> iced::widget::Container<'a, M> {
    container(control)
        .padding(look::RING_WIDTH + look::RING_GAP)
        .style(paint.ring(focused))
}

/// The words on the button: "Downloads", the share that has arrived while files come, and "!"
/// when the last to end did not finish.
pub fn button_words(bar: &Bar) -> String {
    let mut face = words::BUTTON.to_string();
    if let Some(fraction) = bar.fraction.filter(|_| bar.running) {
        face.push_str(&format!(" {}%", (fraction * 100.0).floor() as u32));
    } else if bar.running {
        face.push_str(" …");
    }
    if bar.failed && !bar.running {
        face.push_str(" !");
    }
    face
}

/// The share in whole hundredths.
fn hundredths(fraction: Option<f32>) -> u16 {
    fraction.map_or(0, |fraction| {
        (fraction * 100.0).round().clamp(0.0, 100.0) as u16
    })
}

/// The line of the button, which fills from the left as far as `fraction`. It is there, empty,
/// when there is nothing to show, so that nothing moves when it fills.
fn line<'a, M: 'a>(paint: Paint, fraction: Option<f32>) -> Element<'a, M> {
    let filled = hundredths(fraction);
    // A portion of nothing is drawn as a whole line by Iced, so the two ends are left out.
    let mut parts: Vec<Element<'a, M>> = Vec::new();
    if filled > 0 {
        parts.push(
            container(Space::new())
                .width(Length::FillPortion(filled))
                .height(LINE_HEIGHT)
                .style(paint.loading())
                .into(),
        );
    }
    if filled < 100 {
        parts.push(
            container(Space::new())
                .width(Length::FillPortion(100 - filled))
                .height(LINE_HEIGHT)
                .into(),
        );
    }
    row(parts).width(Fill).into()
}

/// The bar of a row: what has arrived, over the whole length.
fn bar_of_a_row<'a, M: 'a>(paint: Paint, fraction: Option<f32>) -> Element<'a, M> {
    let filled = hundredths(fraction);
    let height = look::DOWNLOADS_BAR_HEIGHT;
    let whole = container(Space::new())
        .width(Fill)
        .height(height)
        .style(paint.not_arrived());
    let mut stack = Stack::new().push(whole);
    if filled > 0 {
        let arrived = container(Space::new())
            .width(Length::FillPortion(filled))
            .height(height)
            .style(paint.arrived());
        let mut parts = row![arrived].width(Fill);
        if filled < 100 {
            parts = parts.push(Space::new().width(Length::FillPortion(100 - filled)));
        }
        stack = stack.push(parts);
    }
    container(stack)
        .padding(Padding {
            top: look::DOWNLOADS_BAR_GAP - look::LINE_GAP,
            ..Padding::ZERO
        })
        .into()
}

/// What the button shows in a narrow window, where its words go first (rule D12 of the address
/// field): the share, or "…" for a file of unknown size, and "!" when the last to end did not
/// finish. `None` when there is neither, and the button shows its icon.
pub fn narrow_words(bar: &Bar) -> Option<String> {
    let words = button_words(bar);
    let rest = words.strip_prefix(words::BUTTON).unwrap_or(&words).trim();
    (!rest.is_empty()).then(|| rest.to_owned())
}

/// The room that the line takes under the words. Without a line there is none, and the words
/// stand in the middle of the button.
fn line_room(bar: &Bar) -> f32 {
    if bar.running {
        look::DOWNLOADS_LINE_BOTTOM + LINE_HEIGHT
    } else {
        0.0
    }
}

/// The downloads button, after the address field: its words and, near its lower edge, the line
/// that fills. `narrow` leaves the words out.
pub fn button_of<'a, M: Clone + 'static>(
    paint: Paint,
    bar: &Bar,
    narrow: bool,
    scale: f32,
    focused: bool,
    press: M,
) -> Element<'a, M> {
    let words = if narrow {
        narrow_words(bar)
    } else {
        Some(button_words(bar))
    };
    let face: Element<'a, M> = match words {
        Some(words) => text(words)
            .size(look::SMALL_TEXT)
            .height(Fill)
            .align_y(iced::Center)
            .into(),
        None => container(Picture::new(Icon::Downloads, look::ICON_DOWNLOAD, scale))
            .center_y(Fill)
            .into(),
    };
    let face = crate::animate::button(
        paint,
        button(face)
            .height(look::TARGET)
            .padding(iced::Padding {
                left: look::DOWNLOADS_PADDING,
                right: look::DOWNLOADS_PADDING,
                bottom: line_room(bar),
                top: 0.0,
            })
            .on_press(press),
        paint.button(),
        true,
    );
    let mut stack = Stack::new().push(face);
    if bar.running {
        stack = stack.push(
            container(line(paint, bar.fraction))
                .height(Fill)
                .align_bottom(Fill)
                .padding(iced::Padding {
                    left: look::DOWNLOADS_LINE_INSET,
                    right: look::DOWNLOADS_LINE_INSET,
                    bottom: look::DOWNLOADS_LINE_BOTTOM,
                    top: 0.0,
                }),
        );
    }
    ring(paint, container(stack).id(Id::new(BUTTON_ID)), focused).into()
}

/// The picture at the start of a row: a text or PDF file, an archive, or any other.
fn kind_of(name: &str) -> Icon {
    let extension = name
        .rsplit_once('.')
        .map(|(_, extension)| extension.to_ascii_lowercase());
    match extension.as_deref() {
        Some("txt" | "md" | "pdf" | "doc" | "docx" | "odt" | "rtf") => Icon::TextFile,
        Some("zip" | "7z" | "rar" | "tar" | "gz" | "tgz" | "bz2" | "xz" | "zst") => Icon::Archive,
        _ => Icon::Page,
    }
}

/// What draws the rows: the screen, and what is the same for each of them.
struct Draw<'s, M> {
    paint: Paint,
    screen: &'s Screen,
    /// The screen's stops, so that each control knows its number.
    stops: Vec<Stop>,
    focus: Option<usize>,
    press: fn(usize) -> M,
    id_of: fn(usize) -> Id,
    around: Around<M>,
}

impl<'a, M: Clone + 'static> Draw<'_, M> {
    fn number(&self, stop: Stop) -> usize {
        self.stops
            .iter()
            .position(|other| *other == stop)
            .unwrap_or_default()
    }

    fn keyboard(&self, stop: Stop) -> bool {
        self.focus == Some(self.number(stop))
    }

    fn pressed(&self, stop: Stop) -> M {
        (self.press)(self.number(stop))
    }

    /// The widget of a stop, with the id that its place is asked by.
    fn placed(&self, stop: Stop, widget: impl Into<Element<'a, M>>) -> Element<'a, M> {
        container(widget).id((self.id_of)(self.number(stop))).into()
    }

    /// A button with words.
    fn worded(&self, stop: Stop, label: &str) -> Element<'a, M> {
        let face = crate::animate::button(
            self.paint,
            button(container(text(label.to_owned()).size(look::TEXT)).center_y(Fill))
                .height(look::LIST_BUTTON)
                .padding([0.0, look::BUTTON_SIDE])
                .on_press(self.pressed(stop)),
            self.paint.button(),
            true,
        );
        self.placed(
            stop,
            sidebar_view::ringed(self.paint, face, self.keyboard(stop)),
        )
    }

    /// A button that is a picture alone.
    fn pictured(&self, stop: Stop, icon: Icon, size: f32) -> Element<'a, M> {
        self.placed(
            stop,
            list_view::icon_button_sized(
                self.paint,
                icon,
                size,
                self.around.scale,
                self.keyboard(stop),
                self.pressed(stop),
            ),
        )
    }

    /// The three dots, with the menu under them while it is open.
    fn dots(&self, at: usize, view: &RowView) -> Element<'a, M> {
        let stop = Stop::More { row: at };
        let dots = self.pictured(stop, Icon::More, look::LIST_BUTTON_ICON);
        if self.screen.menu != Some(view.id) {
            return dots;
        }
        let entries = self
            .screen
            .row_stops(at)
            .into_iter()
            .filter(|stop| matches!(self.screen.action_of(*stop), Some((_, Action::Remove))))
            .map(|stop| {
                self.placed(
                    stop,
                    list_view::menu_entry(
                        self.paint,
                        None,
                        Action::Remove.label().to_owned(),
                        self.around.scale,
                        self.keyboard(stop),
                        self.pressed(stop),
                    ),
                )
            })
            .collect();
        Popup::new(
            dots,
            list_view::menu(self.paint, entries),
            self.around.close.clone(),
            look::LINE_GAP,
            0.0,
        )
        .into()
    }

    /// One row: the square, the name over the line of its state and, while it runs, how far it
    /// is; then the buttons that fit the state.
    fn row(&self, at: usize) -> Element<'a, M> {
        let view = &self.screen.rows[at];
        // The state is in words (rule DL8), so none of them is cut: the line wraps.
        let detail = container(
            text(view.detail())
                .size(look::SMALL_TEXT)
                .wrapping(text::Wrapping::WordOrGlyph),
        )
        .style(self.paint.quiet(true));
        let mut about = column![
            list_view::line(view.name.clone(), look::TEXT, fonts::BOLD),
            detail,
        ]
        .spacing(look::LINE_GAP)
        .width(Fill);
        if view.fraction.is_some() {
            about = about.push(bar_of_a_row(self.paint, view.fraction));
        }
        let mut buttons = row![].align_y(iced::Center);
        for stop in self.screen.row_stops(at) {
            let widget = match (stop, self.screen.action_of(stop)) {
                (Stop::More { .. }, _) => self.dots(at, view),
                (_, Some((_, Action::Pause))) => {
                    self.pictured(stop, Icon::Pause, look::LIST_BUTTON_ICON)
                },
                (_, Some((_, Action::Cancel))) => {
                    self.pictured(stop, Icon::CloseTab, look::LIST_CROSS_ICON)
                },
                (_, Some((_, Action::ShowInFolder))) => {
                    self.pictured(stop, Icon::OpenFolder, look::LIST_BUTTON_ICON)
                },
                // In the menu.
                (_, Some((_, Action::Remove))) => continue,
                (_, Some((_, action))) => self.worded(stop, action.label()),
                _ => continue,
            };
            buttons = buttons.push(widget);
        }
        let line = row![
            list_view::tile(self.paint, kind_of(&view.name), self.around.scale),
            about,
            buttons,
        ]
        .spacing(look::LIST_ROW_GAP)
        .align_y(iced::Center);
        // A row with a bar has more room over and under it.
        let pad = if view.fraction.is_some() {
            look::LIST_RUNNING_PAD
        } else {
            look::LIST_ROW_PAD
        };
        container(line)
            .padding([pad, side_of_a_row(self.screen.panel)])
            .width(Fill)
            .into()
    }

    /// Words in the quiet colour.
    fn quiet(&self, words: impl ToString, size: f32) -> Element<'a, M> {
        container(text(words.to_string()).size(size))
            .style(self.paint.quiet(true))
            .into()
    }
}

/// The room at the sides of a row. In the panel it is measured from the panel's edge, inside
/// which the panel has a room of its own.
fn side_of_a_row(panel: bool) -> f32 {
    if panel {
        look::DOWNLOADS_PANEL_SIDE - look::PANEL_PADDING
    } else {
        look::ROW_SIDE
    }
}

/// The panel that hangs from the button: the last five and the way to all of them (rule DL6).
pub fn panel<'a, M: Clone + 'static>(
    paint: Paint,
    screen: &Screen,
    focus: Option<usize>,
    press: fn(usize) -> M,
    around: Around<M>,
) -> Element<'a, M> {
    let draw = Draw {
        paint,
        screen,
        stops: screen.stops(),
        focus,
        press,
        id_of: panel_stop_id,
        around,
    };
    let rule = || {
        container(Space::new())
            .width(Fill)
            .height(look::EDGE_WIDTH)
            .style(paint.rule())
    };
    let mut body = column![].width(Fill);
    if let Some(empty) = screen.empty_words() {
        body = body.push(
            container(text(empty).size(look::TEXT))
                .padding([look::LIST_ROW_PAD, side_of_a_row(true)]),
        );
    }
    for at in 0..screen.rows.len() {
        body = body
            .push(container(draw.row(at)).id(panel_row_id(at)))
            .push(rule());
    }
    let mut foot = row![
        draw.worded(Stop::ShowAll, words::SHOW_ALL),
        Space::new().width(Fill)
    ]
    .align_y(iced::Center);
    if screen.total > 0 {
        foot = foot.push(draw.worded(Stop::Clear, words::CLEAR));
    }
    // Every button has the room of its ring round it, which is a part of each distance.
    let ring = look::RING_WIDTH;
    let mut foot = column![foot].spacing(look::DOWNLOADS_FOOT_GAP - ring);
    // Under the note, or under the buttons with their ring, the panel's own room follows.
    let mut under = look::DOWNLOADS_FOOT_PAD - look::PANEL_PADDING;
    if screen.total > 0 {
        foot = foot
            .push(container(draw.quiet(words::CLEAR_NOTE, look::SMALL_TEXT)).padding([0.0, ring]));
    } else {
        under -= ring;
    }
    let side = look::DOWNLOADS_PANEL_SIDE - look::PANEL_PADDING - ring;
    body = body.push(container(foot).padding(Padding {
        top: look::DOWNLOADS_FOOT_PAD - ring,
        bottom: under,
        left: side,
        right: side,
    }));
    let scrolling = scrollable(tap::area(body, None))
        .id(Id::new(PANEL_SCROLL_ID))
        .height(Length::Shrink);
    container(scrolling)
        .padding(look::PANEL_PADDING)
        .width(PANEL_WIDTH)
        .max_height(look::PANEL_MAX_HEIGHT)
        .style(paint.panel())
        .id(Id::new(PANEL_ID))
        .into()
}

/// The page `about:downloads` (rule DL7): the search field, the head with "Clear the list" and
/// "Open folder", then what is in progress and the days, each a heading over a card of rows.
pub fn page<'a, M: Clone + 'static>(
    paint: Paint,
    screen: &Screen,
    focus: Option<usize>,
    press: fn(usize) -> M,
    rows: Option<Element<'a, M>>,
    around: Around<M>,
) -> Element<'a, M> {
    let narrow = around.narrow;
    let draw = Draw {
        paint,
        screen,
        stops: screen.stops(),
        focus,
        press,
        id_of: page_stop_id,
        around,
    };
    let search = draw.placed(
        Stop::Search,
        list_view::search(
            paint,
            words::SEARCH_LABEL,
            &screen.search,
            draw.keyboard(Stop::Search),
            draw.around.scale,
            draw.pressed(Stop::Search),
        ),
    );
    let mut buttons = Vec::new();
    if screen.total > 0 {
        buttons.push(draw.worded(Stop::Clear, words::CLEAR));
    }
    buttons.push(draw.placed(
        Stop::OpenFolder,
        list_view::button_with(
            paint,
            Icon::OpenFolder,
            words::OPEN_FOLDER.to_owned(),
            draw.around.scale,
            draw.keyboard(Stop::OpenFolder),
            draw.pressed(Stop::OpenFolder),
        ),
    ));
    let mut body = Vec::new();
    if let Some(empty) = screen.empty_words() {
        body.push(draw.quiet(empty, look::TEXT));
    }
    for (number, group) in screen.groups.iter().enumerate() {
        let heading = row![
            text(group.heading.clone())
                .size(look::SUBHEADING)
                .font(fonts::BOLD),
            draw.quiet(group.rows.len(), look::SMALL_TEXT),
        ]
        .spacing(look::LIST_GROUP_BOTTOM)
        .align_y(iced::Bottom);
        body.push(
            container(heading)
                .padding(Padding {
                    top: if number > 0 {
                        look::LIST_GROUP_TOP
                    } else {
                        0.0
                    },
                    bottom: look::LIST_GROUP_BOTTOM,
                    ..Padding::ZERO
                })
                .into(),
        );
        let lines = group.rows.clone().map(|at| draw.row(at)).collect();
        body.push(list_view::card(paint, lines));
    }
    let parts = list_view::Parts {
        search: Some(search),
        title: Some(
            text(screen.heading())
                .size(look::HEADING)
                .font(fonts::BOLD)
                .into(),
        ),
        sentence: Some(draw.quiet(words::SENTENCE, look::TEXT)),
        buttons,
        body,
        said: None,
        undo: None,
    };
    container(list_view::frame(paint, MAIN_ID, parts, rows, narrow))
        .id(Id::new(PAGE_ID))
        .width(Fill)
        .height(Fill)
        .into()
}

/// The parts whose place is asked for, each with the id it has in Iced.
pub fn wanted(state: &crate::access::State) -> Vec<(Id, crate::access::Part)> {
    use crate::access::Part;
    let mut parts = Vec::new();
    if let Some(bar) = &state.downloads {
        parts.push((Id::new(BUTTON_ID), Part::Downloads));
        if let Some(screen) = &bar.panel {
            parts.push((Id::new(PANEL_ID), Part::DownloadsPanel));
            for index in 0..screen.stops().len() {
                parts.push((panel_stop_id(index), Part::DownloadsPanelStop(index)));
            }
            for index in 0..screen.rows.len() {
                parts.push((panel_row_id(index), Part::DownloadsPanelRow(index)));
            }
        }
    }
    if let Some(screen) = &state.downloads_page {
        parts.push((Id::new(PAGE_ID), Part::DownloadsPage));
        for index in 0..screen.stops().len() {
            parts.push((page_stop_id(index), Part::DownloadsPageStop(index)));
        }
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bar(running: bool, failed: bool, fraction: Option<f32>) -> Bar {
        Bar {
            name: String::new(),
            fraction,
            failed,
            running,
            panel: None,
        }
    }

    #[test]
    fn only_a_running_download_keeps_room_for_the_line() {
        assert_eq!(line_room(&bar(false, false, None)), 0.0);
        assert_eq!(line_room(&bar(false, true, None)), 0.0);
        assert!(line_room(&bar(true, false, None)) > 0.0);
    }

    #[test]
    fn the_square_of_a_row_says_what_kind_of_file_it_is() {
        for (name, icon) in [
            ("report.PDF", Icon::TextFile),
            ("photos.zip", Icon::Archive),
            ("setup.exe", Icon::Page),
            ("zip", Icon::Page),
        ] {
            assert_eq!(kind_of(name), icon, "{name}");
        }
    }

    /// Rule DL8: the state of a row is in words, and the narrow panel cuts none of them.
    #[test]
    fn the_panel_shows_the_whole_state_of_a_row() {
        use iced::advanced::layout::{Layout, Limits};
        use iced::advanced::widget::{Operation, Tree};
        use iced::{Font, Pixels, Rectangle, Size};

        struct Words(Vec<String>);

        impl Operation for Words {
            fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
                operate(self);
            }

            fn text(&mut self, _id: Option<&Id>, _bounds: Rectangle, text: &str) {
                self.0.push(text.to_owned());
            }
        }

        let mut list = crate::download_list::List::in_memory();
        list.add(crate::download::Entry {
            id: 0,
            name: "photos.zip".to_owned(),
            folder: "/tmp".to_owned(),
            url: "https://a-rather-long-name.shop.example.net/photos.zip".to_owned(),
            ask_url: String::new(),
            host: "a-rather-long-name.shop.example.net".to_owned(),
            state: crate::download::State::Finished,
            received: 12_000_000,
            total: Some(12_000_000),
            accepts_ranges: false,
            validator: None,
            referrer: None,
            repeatable: true,
            started: 0,
        });
        let screen = Screen::panel(&list);
        let paint = Paint::new(look::Colours::new(
            look::Scheme::Fjord,
            look::Variant::Light,
            &look::System::default(),
        ));
        let around = Around {
            narrow: false,
            scale: 1.0,
            close: (),
        };
        let mut element = panel(paint, &screen, None, |_| (), around);
        let mut tree = Tree::new(&element);
        let renderer = crate::drawing::processor_renderer(Font::DEFAULT, Pixels(look::TEXT));
        let limits = Limits::new(Size::ZERO, Size::new(1000.0, 700.0));
        let node = element
            .as_widget_mut()
            .layout(&mut tree, &renderer, &limits);
        let mut words = Words(Vec::new());
        element
            .as_widget_mut()
            .operate(&mut tree, Layout::new(&node), &renderer, &mut words);
        let detail = screen.rows[0].detail();
        assert!(words.0.contains(&detail), "{detail:?} in {:?}", words.0);
    }

    /// Rule D12 of the address field: in a narrow window the words of the button go first, and
    /// the share and the mark of a failure stay.
    #[test]
    fn a_narrow_button_keeps_the_share_and_the_mark() {
        for (running, failed, fraction, words) in [
            (true, false, Some(0.45), Some("45%")),
            (true, false, None, Some("…")),
            (false, true, None, Some("!")),
            (true, true, Some(0.45), Some("45%")),
            (false, false, None, None),
        ] {
            assert_eq!(
                narrow_words(&bar(running, failed, fraction)).as_deref(),
                words
            );
        }
    }
}
